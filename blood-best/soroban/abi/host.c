// The only C in the project. It names Soroban's host imports, because Blood can't set a wasm import
// module (it always writes "env"): each `sb_*` symbol forwards to the real `module.name`. It also
// lays out what the host reads from linear memory. No contract logic belongs here.
// Names come from rs-soroban-env/soroban-env-common/env.json.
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
HOST("x", "4", sb_ledger_timestamp, P0, ())
HOST("x", "7", sb_current_address, P0, ())
HOST("d", "_", sb_call, P3, (a, b, c))
HOST("i", "6", sb_i128_new, P2, (a, b))
HOST("i", "7", sb_i128_lo, P1, (a))
HOST("i", "8", sb_i128_hi, P1, (a))
HOST("x", "0", sb_compare, P2, (a, b))

// Blood passes a slice as (pointer, length). The host wants each number as a U32Val.
typedef __SIZE_TYPE__ N;
#define U32VAL(n) ((V)(N)(n) << 32 | 4)
HOST("v", "g", vec_from_memory, P2, (a, b))
HOST("m", "9", map_from_memory, P3, (a, b, c))
HOST("m", "a", map_to_memory, P4, (a, b, c, d))

V sb_vec_of(const V *items, N count) { return vec_from_memory(U32VAL(items), U32VAL(count)); }

// Splits "a,b,c" into the table of names the host wants. Traps unless there are `count` names.
typedef struct { const char *start; N len; } Name;
enum { MAX_FIELDS = 16 };
static void split(const char *names, N len, Name *table, N count) {
  N found = 0, start = 0;
  if (count > MAX_FIELDS) __builtin_trap();
  for (N i = 0; i <= len; i++) {
    if (i < len && names[i] != ',') continue;
    if (found == count) __builtin_trap();
    table[found++] = (Name){names + start, i - start};
    start = i + 1;
  }
  if (found != count) __builtin_trap();
}
V sb_struct_pack(const char *names, N len, const V *values, N count) {
  Name table[MAX_FIELDS];
  split(names, len, table, count);
  return map_from_memory(U32VAL(table), U32VAL(values), U32VAL(count));
}
V sb_struct_unpack(V from, const char *names, N len, V *values, N count) {
  Name table[MAX_FIELDS];
  split(names, len, table, count);
  return map_to_memory(from, U32VAL(table), U32VAL(values), U32VAL(count));
}
