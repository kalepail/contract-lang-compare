//! Two pure functions: an exact constant-product quote and a prime-counting benchmark.
#![no_std]
use soroban_sdk::{contract, contracterror, contractimpl, Env, U256};

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Error {
    BadInput = 1,
    TooBig = 2,
}

const MAX: i128 = 1 << 110;
const BPS: u32 = 10_000;

#[contract]
pub struct Calc;

#[contractimpl]
impl Calc {
    /// The output of a constant-product swap, rounded down, with the fee taken from the input.
    pub fn quote(
        env: Env,
        reserve_in: i128,
        reserve_out: i128,
        amount_in: i128,
        fee_bps: u32,
    ) -> Result<i128, Error> {
        if reserve_in <= 0 || reserve_out <= 0 || amount_in <= 0 || fee_bps > BPS {
            return Err(Error::BadInput);
        }
        if reserve_in > MAX || reserve_out > MAX || amount_in > MAX {
            return Err(Error::TooBig);
        }
        // Both stay under 2^125. Only the product with `reserve_out` needs more than 128 bits.
        let net = amount_in as u128 * (BPS - fee_bps) as u128;
        let divisor = reserve_in as u128 * BPS as u128 + net;
        let result = U256::from_u128(&env, net)
            .mul(&U256::from_u128(&env, reserve_out as u128))
            .div(&U256::from_u128(&env, divisor));
        // Fits: the result is less than `reserve_out`.
        Ok(result.to_u128().unwrap() as i128)
    }

    /// How many primes are at most `n`, by trial division.
    pub fn primes(n: u32) -> u32 {
        let mut count = 0;
        let mut k = 2;
        while k <= n as u64 {
            // The last divisor always ends the search, as its square is over u32::MAX. Stating the
            // bound lets the compiler drop the overflow checks.
            for d in 2..=65_536u64 {
                if d * d > k {
                    count += 1;
                    break;
                }
                if k % d == 0 {
                    break;
                }
            }
            k += 1;
        }
        count
    }
}

#[cfg(test)]
mod test;
