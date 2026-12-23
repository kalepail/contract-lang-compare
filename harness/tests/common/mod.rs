//! Finds the builds to judge. Every test runs on each of them and names the one that failed.
//! LANGS=soro,rust picks languages; WASM_DIR=path judges `<contract>-<lang>.wasm` from elsewhere.
#![allow(dead_code)]
use soroban_sdk::testutils::EnvTestConfig;
use soroban_sdk::{xdr, Env};

pub fn langs() -> Vec<String> {
    std::env::var("LANGS").unwrap_or("rust,soro,blood".into()).split(',').map(String::from).collect()
}

pub fn wasm(contract: &str, lang: &str) -> Vec<u8> {
    let dir = std::env::var("WASM_DIR").unwrap_or(format!("{}/../build", env!("CARGO_MANIFEST_DIR")));
    let path = format!("{dir}/{contract}-{lang}.wasm");
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The unmodified Rust build, whatever WASM_DIR says: it sets the expected events and interface.
pub fn reference(contract: &str) -> Vec<u8> {
    std::fs::read(format!("{}/../build/{contract}-rust.wasm", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

pub fn env() -> Env {
    let env = Env::new_with_config(EnvTestConfig { capture_snapshot_at_drop: false });
    env.mock_all_auths();
    env
}

pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: usize) -> usize {
        self.next() as usize % n
    }
    pub fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())]
    }
}

/// `Ok(value)`, `Err(Some(code))` for a numbered contract error, `Err(None)` for any other failure.
pub fn call<T: soroban_sdk::TryFromVal<Env, soroban_sdk::Val>>(
    env: &Env,
    contract: &soroban_sdk::Address,
    function: &str,
    args: soroban_sdk::Vec<soroban_sdk::Val>,
) -> Result<T, Option<u32>> {
    let name = soroban_sdk::Symbol::new(env, function);
    match env.try_invoke_contract::<T, soroban_sdk::Error>(contract, &name, args) {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(_)) => panic!("{function} returned a value of the wrong type"),
        Err(Ok(e)) if e.is_type(xdr::ScErrorType::Contract) => Err(Some(e.get_code())),
        Err(_) => Err(None),
    }
}

/// What a caller can see: functions with their argument types, structs, error codes.
/// Return types leave out `Result`, because a contract may publish `T` and still fail with a code.
pub fn interface(wasm: &[u8]) -> Vec<String> {
    use xdr::{ReadXdr, ScSpecEntry as E, ScSpecTypeDef as T};
    let bytes = section(wasm, 0, Some("contractspecv0"));
    let mut reader = xdr::Limited::new(std::io::Cursor::new(bytes), xdr::Limits::none());
    let mut out = vec![];
    for entry in E::read_xdr_iter(&mut reader).map(|e| e.unwrap()) {
        match entry {
            E::FunctionV0(f) => {
                let args: Vec<_> = f.inputs.iter().map(|i| format!("{}: {:?}", i.name.to_utf8_string_lossy(), i.type_)).collect();
                let ret = match f.outputs.first() {
                    Some(T::Result(r)) => format!("{:?}", r.ok_type),
                    Some(t) => format!("{t:?}"),
                    None => "Void".into(),
                };
                out.push(format!("fn {}({}) -> {}", f.name.to_utf8_string_lossy(), args.join(", "), ret));
            }
            E::UdtStructV0(s) => {
                let fields: Vec<_> = s.fields.iter().map(|f| format!("{}: {:?}", f.name.to_utf8_string_lossy(), f.type_)).collect();
                out.push(format!("struct {} {{{}}}", s.name.to_utf8_string_lossy(), fields.join(", ")));
            }
            E::UdtErrorEnumV0(e) => {
                for c in e.cases.iter() {
                    out.push(format!("error {}::{} = {}", e.name.to_utf8_string_lossy(), c.name.to_utf8_string_lossy(), c.value));
                }
            }
            _ => {} // Private storage key types and event schemas.
        }
    }
    out.sort();
    out
}

/// Every exported function. All of them can be called by anyone, whether the spec lists them or not.
pub fn exported_functions(wasm: &[u8]) -> Vec<String> {
    let bytes = section(wasm, 7, None);
    let mut p = 0;
    let mut out = vec![];
    for _ in 0..leb(&bytes, &mut p) {
        let len = leb(&bytes, &mut p);
        let name = String::from_utf8(bytes[p..p + len].to_vec()).unwrap();
        p += len;
        let kind = bytes[p];
        p += 1;
        leb(&bytes, &mut p);
        if kind == 0 && name != "_" {
            out.push(name);
        }
    }
    out.sort();
    out
}

fn leb(bytes: &[u8], p: &mut usize) -> usize {
    let (mut value, mut shift) = (0usize, 0);
    loop {
        let byte = bytes[*p];
        *p += 1;
        value |= ((byte & 127) as usize) << shift;
        shift += 7;
        if byte < 128 {
            return value;
        }
    }
}

fn section(wasm: &[u8], want: u8, name: Option<&str>) -> Vec<u8> {
    let mut p = 8;
    while p < wasm.len() {
        let id = wasm[p];
        p += 1;
        let size = leb(wasm, &mut p);
        let end = p + size;
        if id == want {
            let Some(name) = name else { return wasm[p..end].to_vec() };
            let len = leb(wasm, &mut p);
            if &wasm[p..p + len] == name.as_bytes() {
                return wasm[p + len..end].to_vec();
            }
        }
        p = end;
    }
    panic!("no section {want} {name:?}");
}

/// Ledgers left on each of a contract's stored entries, as (is the instance, ledgers).
/// Fails on temporary storage: it's deleted when it runs out, so it can't hold money.
pub fn lifetimes(env: &Env, contract: &soroban_sdk::Address) -> Vec<(bool, u32)> {
    let now = env.ledger().sequence();
    let entries = env.to_ledger_snapshot().ledger_entries.into_iter();
    entries.filter_map(|(key, (_, until))| match *key {
        xdr::LedgerKey::ContractData(d) if xdr::ScAddress::from(contract) == d.contract => {
            assert_eq!(d.durability, xdr::ContractDataDurability::Persistent, "temporary storage: {:?}", d.key);
            Some((d.key == xdr::ScVal::LedgerKeyContractInstance, until.unwrap() - now))
        }
        _ => None,
    }).collect()
}

pub fn check_interface(contract: &str) {
    let want = interface(&reference(contract));
    for lang in langs() {
        let wasm = wasm(contract, &lang);
        assert_eq!(interface(&wasm), want, "{contract} {lang}");
        let listed = want.iter().filter_map(|l| l.strip_prefix("fn ")?.split('(').next().map(String::from));
        assert_eq!(exported_functions(&wasm), listed.collect::<Vec<_>>(), "{contract} {lang} exports");
    }
}
