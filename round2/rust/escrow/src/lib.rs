//! Holds a buyer's tokens until they are released to the seller or refunded.
#![no_std]
use soroban_sdk::{
    contract, contracterror, contractevent, contractimpl, contracttype, symbol_short,
    token::TokenClient, Address, Env, Symbol,
};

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
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Escrow {
    pub amount: i128,
    pub buyer: Address,
    pub deadline: u64,
    pub seller: Address,
    pub state: u32,
}

const OPEN: u32 = 0;
const RELEASED: u32 = 1;
const REFUNDED: u32 = 2;

#[contractevent(data_format = "single-value")]
pub struct Open {
    #[topic]
    pub id: u64,
    pub amount: i128,
}

#[contractevent(data_format = "single-value")]
pub struct Release {
    #[topic]
    pub id: u64,
    pub amount: i128,
}

#[contractevent(data_format = "single-value")]
pub struct Refund {
    #[topic]
    pub id: u64,
    pub amount: i128,
}

/// About 31 days of 5-second ledgers.
const TTL: u32 = 535_680;

// Instance storage. Escrows are in persistent storage, keyed by their bare id.
const TOKEN: Symbol = symbol_short!("token");
const ARBITER: Symbol = symbol_short!("arbiter");
const NEXT_ID: Symbol = symbol_short!("next_id");

#[contract]
pub struct EscrowContract;

fn save(env: &Env, id: u64, escrow: &Escrow) {
    let storage = env.storage().persistent();
    storage.set(&id, escrow);
    storage.extend_ttl(&id, TTL, TTL);
}

fn token(env: &Env) -> TokenClient<'_> {
    let token: Address = env.storage().instance().get(&TOKEN).unwrap();
    TokenClient::new(env, &token)
}

fn load_open(env: &Env, id: u64) -> Result<Escrow, Error> {
    let escrow = EscrowContract::get(env.clone(), id)?;
    if escrow.state != OPEN {
        return Err(Error::NotOpen);
    }
    Ok(escrow)
}

/// Closes an open escrow and pays it out. The caller has checked that this is allowed.
fn pay_out(env: &Env, id: u64, mut escrow: Escrow, to_seller: bool) {
    escrow.state = if to_seller { RELEASED } else { REFUNDED };
    save(env, id, &escrow);
    let amount = escrow.amount;
    let payee = if to_seller { &escrow.seller } else { &escrow.buyer };
    token(env).transfer(&env.current_contract_address(), payee, &amount);
    if to_seller {
        Release { id, amount }.publish(env);
    } else {
        Refund { id, amount }.publish(env);
    }
}

#[contractimpl]
impl EscrowContract {
    pub fn __constructor(env: Env, token: Address, arbiter: Address) {
        let storage = env.storage().instance();
        storage.set(&TOKEN, &token);
        storage.set(&ARBITER, &arbiter);
    }

    /// Moves `amount` tokens from the buyer to this contract and returns the new escrow's id.
    pub fn open(
        env: Env,
        buyer: Address,
        seller: Address,
        amount: i128,
        deadline: u64,
    ) -> Result<u64, Error> {
        if amount <= 0 {
            return Err(Error::BadAmount);
        }
        if deadline <= env.ledger().timestamp() {
            return Err(Error::BadDeadline);
        }
        buyer.require_auth();

        let storage = env.storage().instance();
        let id: u64 = storage.get(&NEXT_ID).unwrap_or(0);
        storage.set(&NEXT_ID, &(id + 1));
        // The instance and code must live as long as the escrow does.
        storage.extend_ttl(TTL, TTL);

        token(&env).transfer(&buyer, env.current_contract_address(), &amount);
        save(&env, id, &Escrow { amount, buyer, deadline, seller, state: OPEN });
        Open { id, amount }.publish(&env);
        Ok(id)
    }

    /// The buyer pays the seller.
    pub fn release(env: Env, id: u64) -> Result<(), Error> {
        let escrow = load_open(&env, id)?;
        escrow.buyer.require_auth();
        pay_out(&env, id, escrow, true);
        Ok(())
    }

    /// Anyone can send the money back to the buyer once the deadline has come.
    pub fn refund(env: Env, id: u64) -> Result<(), Error> {
        let escrow = load_open(&env, id)?;
        if env.ledger().timestamp() < escrow.deadline {
            return Err(Error::TooEarly);
        }
        pay_out(&env, id, escrow, false);
        Ok(())
    }

    /// The arbiter pays the seller or the buyer.
    pub fn resolve(env: Env, id: u64, to_seller: bool) -> Result<(), Error> {
        let escrow = load_open(&env, id)?;
        let arbiter: Address = env.storage().instance().get(&ARBITER).unwrap();
        arbiter.require_auth();
        pay_out(&env, id, escrow, to_seller);
        Ok(())
    }

    pub fn get(env: Env, id: u64) -> Result<Escrow, Error> {
        env.storage().persistent().get(&id).ok_or(Error::NotFound)
    }
}

#[cfg(test)]
mod test;
