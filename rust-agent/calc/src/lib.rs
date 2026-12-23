//! Two pure functions: a swap quote and a prime counter.
#![no_std]
use soroban_sdk::{contract, contracterror, contractimpl, Env, U256};

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Error {
    BadInput = 1,
    TooBig = 2,
}

const FEE_SCALE: u32 = 10_000;
const MAX: i128 = 1 << 110;

#[contract]
pub struct Calc;

#[contractimpl]
impl Calc {
    /// The output of a constant-product swap, with the fee taken from the input, rounded down.
    pub fn quote(
        env: Env,
        reserve_in: i128,
        reserve_out: i128,
        amount_in: i128,
        fee_bps: u32,
    ) -> Result<i128, Error> {
        if reserve_in <= 0 || reserve_out <= 0 || amount_in <= 0 || fee_bps > FEE_SCALE {
            return Err(Error::BadInput);
        }
        if reserve_in > MAX || reserve_out > MAX || amount_in > MAX {
            return Err(Error::TooBig);
        }
        // Each at most 2^110 * 10^4 < 2^124, so their sum fits too.
        let net = amount_in as u128 * (FEE_SCALE - fee_bps) as u128;
        let divisor = reserve_in as u128 * FEE_SCALE as u128 + net;
        // The product can need 234 bits. The quotient is less than reserve_out.
        let wide = |x| U256::from_u128(&env, x);
        let out = wide(net).mul(&wide(reserve_out as u128)).div(&wide(divisor));
        Ok(out.to_u128().unwrap() as i128)
    }

    /// How many primes are at most `n`, by trial division.
    pub fn primes(n: u32) -> u32 {
        let mut count = 0;
        for k in 2..=n {
            if is_prime(k) {
                count += 1;
            }
        }
        count
    }
}

fn is_prime(k: u32) -> bool {
    let mut d = 2u32;
    // Squared as u64: d reaches 2^16 for the largest k.
    while d as u64 * d as u64 <= k as u64 {
        if k % d == 0 {
            return false;
        }
        d += 1;
    }
    true
}

#[cfg(test)]
mod test;
