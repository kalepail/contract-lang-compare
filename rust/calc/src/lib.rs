//! specs/calc.md in idiomatic soroban-sdk Rust.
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

#[contract]
pub struct Calc;

#[contractimpl]
impl Calc {
    pub fn quote(env: Env, reserve_in: i128, reserve_out: i128, amount_in: i128, fee_bps: u32) -> Result<i128, Error> {
        if reserve_in <= 0 || reserve_out <= 0 || amount_in <= 0 || fee_bps > 10_000 {
            return Err(Error::BadInput);
        }
        if reserve_in > MAX || reserve_out > MAX || amount_in > MAX {
            return Err(Error::TooBig);
        }
        // Both fit: 2^110 * 10_000 * 2 is under 2^125. Only the product below needs 256 bits.
        let net = amount_in * (10_000 - fee_bps) as i128;
        let divisor = reserve_in * 10_000 + net;
        let wide = |n: i128| U256::from_u128(&env, n as u128);
        let out = wide(net).mul(&wide(reserve_out)).div(&wide(divisor));
        Ok(out.to_u128().unwrap() as i128)
    }

    pub fn primes(_env: Env, n: u32) -> u32 {
        let mut count = 0;
        for k in 2..=n {
            let mut d = 2;
            while d * d <= k && k % d != 0 {
                d += 1;
            }
            if d * d > k {
                count += 1;
            }
        }
        count
    }
}
