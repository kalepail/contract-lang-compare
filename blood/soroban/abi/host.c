// The only C in the project: it names Soroban's host imports. Blood can't set a wasm import
// module (it always writes "env"), so each `sb_*` symbol forwards to the real `module.name`.
// Names come from rs-soroban-env/soroban-env-common/env.json. No logic belongs here.
typedef unsigned long long V;
#ifdef __wasm__
#define HOST(mod, name, sym, params, args) \
  __attribute__((import_module(mod), import_name(name))) V imp_##sym params; \
  V sym params { return imp_##sym args; }
#else // Native tests use the in-memory host; reaching the real one is a mistake.
#define HOST(mod, name, sym, params, args) V sym params { __builtin_trap(); }
#endif
#define P0 (void)
#define P1 (V a)
#define P2 (V a, V b)
#define P3 (V a, V b, V c)
#define P4 (V a, V b, V c, V d)

HOST("l", "0", sb_has, P2, (a, b))
HOST("l", "1", sb_get, P2, (a, b))
HOST("l", "_", sb_put, P3, (a, b, c))
HOST("l", "7", sb_extend_data_ttl, P4, (a, b, c, d))
HOST("l", "8", sb_extend_instance_ttl, P2, (a, b))
HOST("a", "0", sb_require_auth, P1, (a))
HOST("x", "1", sb_contract_event, P2, (a, b))
HOST("v", "_", sb_vec_new, P0, ())
HOST("v", "6", sb_vec_push_back, P2, (a, b))
HOST("i", "6", sb_i128_new, P2, (a, b))
HOST("i", "7", sb_i128_lo, P1, (a))
HOST("i", "8", sb_i128_hi, P1, (a))
