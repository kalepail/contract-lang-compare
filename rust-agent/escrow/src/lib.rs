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

/// Values of `Escrow::state`.
const OPEN: u32 = 0;
const RELEASED: u32 = 1;
const REFUNDED: u32 = 2;

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Escrow {
    pub amount: i128,
    pub buyer: Address,
    pub deadline: u64,
    pub seller: Address,
    pub state: u32,
}

#[contractevent(topics = ["open"], data_format = "single-value")]
pub struct Open {
    #[topic]
    pub id: u64,
    pub amount: i128,
}

#[contractevent(topics = ["release"], data_format = "single-value")]
pub struct Release {
    #[topic]
    pub id: u64,
    pub amount: i128,
}

#[contractevent(topics = ["refund"], data_format = "single-value")]
pub struct Refund {
    #[topic]
    pub id: u64,
    pub amount: i128,
}

// Instance storage keys. Escrows are in persistent storage, each keyed by its id.
const TOKEN: Symbol = symbol_short!("token");
const ARBITER: Symbol = symbol_short!("arbiter");
const NEXT_ID: Symbol = symbol_short!("next_id");

const DAY: u32 = 17_280;
const LIFETIME: u32 = 31 * DAY; // 535,680 ledgers

#[contract]
pub struct EscrowContract;

fn load_open(env: &Env, id: u64) -> Result<Escrow, Error> {
    let escrow = EscrowContract::get(env.clone(), id)?;
    if escrow.state != OPEN {
        return Err(Error::NotOpen);
    }
    Ok(escrow)
}

fn save(env: &Env, id: u64, escrow: &Escrow) {
    let escrows = env.storage().persistent();
    escrows.set(&id, escrow);
    escrows.extend_ttl(&id, LIFETIME, LIFETIME);
    // An escrow is unusable without the contract itself, so that must live at least as long.
    // The extra day means it is extended at most once a day, not on every call.
    env.storage().instance().extend_ttl(LIFETIME, LIFETIME + DAY);
}

fn token(env: &Env) -> TokenClient<'_> {
    TokenClient::new(env, &env.storage().instance().get(&TOKEN).unwrap())
}

/// Closes an open escrow and pays it out.
fn pay_out(env: &Env, id: u64, mut escrow: Escrow, to_seller: bool) {
    escrow.state = if to_seller { RELEASED } else { REFUNDED };
    save(env, id, &escrow);
    let amount = escrow.amount;
    let to = if to_seller { &escrow.seller } else { &escrow.buyer };
    token(env).transfer(&env.current_contract_address(), to, &amount);
    if to_seller {
        Release { id, amount }.publish(env);
    } else {
        Refund { id, amount }.publish(env);
    }
}

#[contractimpl]
impl EscrowContract {
    pub fn __constructor(env: Env, token: Address, arbiter: Address) {
        env.storage().instance().set(&TOKEN, &token);
        env.storage().instance().set(&ARBITER, &arbiter);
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
        let id: u64 = env.storage().instance().get(&NEXT_ID).unwrap_or(0);
        env.storage().instance().set(&NEXT_ID, &(id + 1));
        let escrow = Escrow { amount, buyer, deadline, seller, state: OPEN };
        save(&env, id, &escrow);
        token(&env).transfer(&escrow.buyer, &env.current_contract_address(), &amount);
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

    /// Anyone returns the money to the buyer once the deadline is reached.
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
