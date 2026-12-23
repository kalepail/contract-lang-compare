# Escrow contract

Holds a buyer's tokens until they are released to the seller or refunded.

Constructor: `__constructor(token: Address, arbiter: Address)`. `token` is a SEP-41 token contract.

| Function | Who must authorize | Behaviour |
|---|---|---|
| `open(buyer: Address, seller: Address, amount: i128, deadline: u64) -> u64` | buyer | Moves `amount` tokens from the buyer to this contract. Returns the new escrow's id. Ids count up from 0. |
| `release(id: u64)` | buyer | Pays the seller. Allowed at any time while open. |
| `refund(id: u64)` | nobody | Pays the buyer back. Allowed once the ledger timestamp is at or past `deadline`. |
| `resolve(id: u64, to_seller: bool)` | arbiter | Pays the seller or the buyer. Allowed at any time while open. |
| `get(id: u64) -> Escrow` | nobody | Reads one escrow. |

`Escrow` is a struct: `amount: i128`, `buyer: Address`, `deadline: u64`, `seller: Address`, `state: u32`.
`state` is 0 while open, 1 once the seller was paid, 2 once the buyer was refunded.

Errors (contract error codes, in the order they are checked):

| Code | Name | When |
|---|---|---|
| 1 | `BadAmount` | `open` with an amount that isn't positive |
| 2 | `BadDeadline` | `open` with a deadline that isn't in the future |
| 3 | `NotFound` | no escrow has this id |
| 4 | `NotOpen` | the escrow was already paid out |
| 5 | `TooEarly` | `refund` before the deadline |

Events: topics `[name, id]` where `name` is the symbol `open`, `release` or `refund` and `id` is a u64;
data is the amount (i128). `resolve` emits `release` or `refund`, depending on who was paid.

A call that fails changes nothing: no balances, no ids used up. Escrows must outlive a long deadline:
extend their storage lifetime to about 31 days (535,680 ledgers) whenever they are written.
Arguments of the wrong type must make the call fail.
