# Calc contract

Two pure functions. No constructor, storage, authorization or events.

## `quote(reserve_in: i128, reserve_out: i128, amount_in: i128, fee_bps: u32) -> i128`

The output of a constant-product swap, with the fee taken from the input:

    net = amount_in * (10000 - fee_bps)
    result = floor(net * reserve_out / (reserve_in * 10000 + net))

The result must be exact: as if every step were computed with unlimited precision.

Errors, in the order they are checked:

| Code | Name | When |
|---|---|---|
| 1 | `BadInput` | a reserve or the amount isn't positive, or `fee_bps` is over 10000 |
| 2 | `TooBig` | a reserve or the amount is over 2^110 |

## `primes(n: u32) -> u32`

How many primes are at most `n`. Use exactly this algorithm, because it's also a benchmark: for each `k`
from 2 to `n`, try each divisor `d` from 2 upwards while `d * d <= k`; stop at the first that divides
`k`; count `k` if none did.

Arguments of the wrong type must make the call fail.
