//! specs/escrow.md in idiomatic soroban-sdk Rust.
#![no_std]
use soroban_sdk::{contract, contracterror, contractimpl, contracttype, symbol_short, token::TokenClient, Address, Env, Symbol};

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Error {
    BadAmount = 1,
    BadDeadline = 2,
    NotFound = 3,
    NotOpen = 4,
    TooEarly = 5,
}

#[contracttype]
#[derive(Clone)]
pub struct Escrow {
    pub amount: i128,
    pub buyer: Address,
    pub deadline: u64,
    pub seller: Address,
    pub state: u32,
}

#[contracttype]
#[derive(Clone)]
enum Key {
    Token,
    Arbiter,
    Next,
    Escrow(u64),
}

const OPEN: u32 = 0;
const RELEASED: u32 = 1;
const REFUNDED: u32 = 2;
const TTL_THRESHOLD: u32 = 518_400;
const TTL_EXTEND_TO: u32 = 535_680;

#[contract]
pub struct EscrowContract;

fn store(env: &Env, id: u64, escrow: &Escrow) {
    let key = Key::Escrow(id);
    env.storage().persistent().set(&key, escrow);
    env.storage().persistent().extend_ttl(&key, TTL_THRESHOLD, TTL_EXTEND_TO);
    env.storage().instance().extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);
}

fn token(env: &Env) -> TokenClient<'_> {
    TokenClient::new(env, &env.storage().instance().get(&Key::Token).unwrap())
}

fn publish(env: &Env, name: Symbol, id: u64, amount: i128) {
    #[allow(deprecated)]
    env.events().publish((name, id), amount);
}

fn load_open(env: &Env, id: u64) -> Result<Escrow, Error> {
    let escrow = EscrowContract::get(env.clone(), id)?;
    if escrow.state != OPEN {
        return Err(Error::NotOpen);
    }
    Ok(escrow)
}

fn settle(env: &Env, id: u64, mut escrow: Escrow, to_seller: bool) {
    let (to, state, name) = if to_seller {
        (escrow.seller.clone(), RELEASED, symbol_short!("release"))
    } else {
        (escrow.buyer.clone(), REFUNDED, symbol_short!("refund"))
    };
    escrow.state = state;
    store(env, id, &escrow);
    token(env).transfer(&env.current_contract_address(), &to, &escrow.amount);
    publish(env, name, id, escrow.amount);
}

#[contractimpl]
impl EscrowContract {
    pub fn __constructor(env: Env, token: Address, arbiter: Address) {
        env.storage().instance().set(&Key::Token, &token);
        env.storage().instance().set(&Key::Arbiter, &arbiter);
    }

    pub fn open(env: Env, buyer: Address, seller: Address, amount: i128, deadline: u64) -> Result<u64, Error> {
        buyer.require_auth();
        if amount <= 0 {
            return Err(Error::BadAmount);
        }
        if deadline <= env.ledger().timestamp() {
            return Err(Error::BadDeadline);
        }
        let id: u64 = env.storage().instance().get(&Key::Next).unwrap_or(0);
        env.storage().instance().set(&Key::Next, &(id + 1));
        store(&env, id, &Escrow { amount, buyer: buyer.clone(), deadline, seller, state: OPEN });
        token(&env).transfer(&buyer, &env.current_contract_address(), &amount);
        publish(&env, symbol_short!("open"), id, amount);
        Ok(id)
    }

    pub fn release(env: Env, id: u64) -> Result<(), Error> {
        let escrow = load_open(&env, id)?;
        escrow.buyer.require_auth();
        settle(&env, id, escrow, true);
        Ok(())
    }

    pub fn refund(env: Env, id: u64) -> Result<(), Error> {
        let escrow = load_open(&env, id)?;
        if env.ledger().timestamp() < escrow.deadline {
            return Err(Error::TooEarly);
        }
        settle(&env, id, escrow, false);
        Ok(())
    }

    pub fn resolve(env: Env, id: u64, to_seller: bool) -> Result<(), Error> {
        let arbiter: Address = env.storage().instance().get(&Key::Arbiter).unwrap();
        arbiter.require_auth();
        let escrow = load_open(&env, id)?;
        settle(&env, id, escrow, to_seller);
        Ok(())
    }

    pub fn get(env: Env, id: u64) -> Result<Escrow, Error> {
        env.storage().persistent().get(&Key::Escrow(id)).ok_or(Error::NotFound)
    }
}
