//! The same token as `token/token.blood`, in idiomatic soroban-sdk Rust, to compare against.
#![no_std]
use soroban_sdk::{contract, contracterror, contractimpl, symbol_short, Address, Env};

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Error {
    NegativeAmount = 1,
    InsufficientBalance = 2,
    Overflow = 3,
}

const TTL_THRESHOLD: u32 = 518_400;
const TTL_EXTEND_TO: u32 = 535_680;

#[contract]
pub struct Token;

fn set_balance(env: &Env, of: &Address, amount: i128) {
    env.storage().persistent().set(of, &amount);
    env.storage().persistent().extend_ttl(of, TTL_THRESHOLD, TTL_EXTEND_TO);
}

fn credit(env: &Env, to: &Address, amount: i128) -> Result<(), Error> {
    let next = Token::balance(env.clone(), to.clone()).checked_add(amount).ok_or(Error::Overflow)?;
    set_balance(env, to, next);
    Ok(())
}

#[contractimpl]
impl Token {
    pub fn __constructor(env: Env, admin: Address) {
        env.storage().instance().set(&symbol_short!("admin"), &admin);
    }

    pub fn mint(env: Env, to: Address, amount: i128) -> Result<(), Error> {
        let admin: Address = env.storage().instance().get(&symbol_short!("admin")).unwrap();
        admin.require_auth();
        if amount < 0 {
            return Err(Error::NegativeAmount);
        }
        credit(&env, &to, amount)?;
        env.storage().instance().extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);
        #[allow(deprecated)]
        env.events().publish((symbol_short!("mint"), to), amount);
        Ok(())
    }

    pub fn transfer(env: Env, from: Address, to: Address, amount: i128) -> Result<(), Error> {
        from.require_auth();
        if amount < 0 {
            return Err(Error::NegativeAmount);
        }
        let held = Self::balance(env.clone(), from.clone());
        if held < amount {
            return Err(Error::InsufficientBalance);
        }
        set_balance(&env, &from, held.checked_sub(amount).ok_or(Error::Overflow)?);
        credit(&env, &to, amount)?;
        env.storage().instance().extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);
        #[allow(deprecated)]
        env.events().publish((symbol_short!("transfer"), from, to), amount);
        Ok(())
    }

    pub fn balance(env: Env, of: Address) -> i128 {
        env.storage().persistent().get(&of).unwrap_or(0)
    }
}
