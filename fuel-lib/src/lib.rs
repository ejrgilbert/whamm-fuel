use std::cell::RefCell;

thread_local! {
    static FUEL: RefCell<i64> = const { RefCell::new(0) };
}

// TODO: check for overflow
#[no_mangle]
pub fn fill(amt: i64) {
    FUEL.with(|fuel| *fuel.borrow_mut() += amt);
}

#[no_mangle]
pub fn consume(amt: i64) {
    FUEL.with(|fuel| {
        let mut fuel = fuel.borrow_mut();
        *fuel = fuel.checked_sub(amt).unwrap_or(0);

        if *fuel <= 0 {
            panic!("out of fuel");
        }
    });
}

#[no_mangle]
pub fn remaining() -> i64 {
    FUEL.with(|fuel| *fuel.borrow())
}
