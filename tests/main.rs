use crate::utils::{run_test, Exp, Test};

mod utils;

// NOTE: All of these test programs are expected to be located in the folder: `tests/programs`

#[test]
fn test_add() {
    let mut test = Test::new("add");
    test.add_base_case(
        0,
        Exp::new_exact(0, 0),
        Exp::new_exact(0, 0)
    );
    test.add_base_case(
        1,
        Exp::new_exact(3, 3),
        Exp::new_exact(3, 3)
    );

    run_test(test);
}

#[test]
fn test_calls() {
    let mut test = Test::new("calls");
    test.add_base_case(
        0,
        Exp::new_exact(1, 1),
        Exp::new_exact(1, 1)
    );
    test.add_base_case(
        1,
        Exp::new_exact(3, 3),
        Exp::new_exact(3, 3)
    );

    run_test(test);
}
#[test]
fn test_globals() {
    let mut test = Test::new("globals");
    test.add_case_with_loops(
        0,
        Exp::new_exact(2, 2),
        vec![(2, Exp::new_exact(6, 6))],
        Exp::new_exact(2, 2),
        vec![(2, Exp::new_exact(6, 6))]
    );
    run_test(test);
}
#[test]
fn test_loads() {
    let mut test = Test::new("loads");
    test.add_base_case(
        0,
        Exp::new_exact(4, 4),
        Exp::new_exact(4, 4)
    );
    run_test(test);
}

#[test]
fn test_mem_ops() {
    let mut test = Test::new("mem-ops");
    test.add_base_case(
        0,
        Exp::new_exact(6, 6),
        Exp::new_exact(6, 6)
    );
    test.add_base_case(
        1,
        Exp::new_exact(1, 1),
        Exp::new_exact(1, 1)
    );

    run_test(test);
}

#[test]
fn test_mem_ops2() {
    let mut test = Test::new("mem-ops2");
    test.add_base_case(
        0,
        Exp::new_exact(6, 6),
        Exp::new_exact(6, 6)
    );

    run_test(test);
}

#[test]
fn test_mem_ops3() {
    let mut test = Test::new("mem-ops3");
    test.add_base_case(
        0,
        Exp::new_exact(3, 3),
        Exp::new_exact(3, 3)
    );
    test.add_base_case(
        1,
        Exp::new_exact(5, 4),
        Exp::new_exact(5, 4)
    );

    run_test(test);
}

#[test]
fn test_params() {
    let mut test = Test::new("params");
    test.add_base_case(
        0,
        Exp::new_exact(5, 6),
        Exp::new_exact(5, 6)
    );
    test.add_base_case(
        1,
        Exp::new_exact(10, 5),
        Exp::new_exact(5, 10)
    );
    test.add_base_case(
        2,
        Exp::new_exact(3, 3),
        Exp::new_exact(3, 3)
    );
    test.add_base_case(
        3,
        Exp::new_exact(5, 5),
        Exp::new_exact(5, 5)
    );
    test.add_base_case(
        4,
        Exp::new_exact(5, 5),
        Exp::new_exact(5, 5)
    );
    test.add_base_case(
        5,
        Exp::new_exact(33, 33),
        Exp::new_exact(33, 33)
    );
    test.add_base_case(
        6,
        Exp::new_exact(1, 1),
        Exp::new_exact(1, 1)
    );
    run_test(test);
}

#[test]
fn test_params_edge1() {
    let mut test = Test::new("params-edge1");
    test.add_base_case(
        0,
        Exp::new_exact(2, 2),
        Exp::new_exact(2, 2)
    );

    test.add_base_case(
        1,
        Exp::new_exact(5, 5),
        Exp::new_exact(5, 5)
    );
    test.add_base_case(
        2,
        Exp::new_exact(2, 2),
        Exp::new_exact(2, 2)
    );
    run_test(test);
}
#[test]
fn test_mem_bulk() {
    let mut test = Test::new("mem-bulk");
    test.add_base_case(0, Exp::new_exact(5, 4), Exp::new_exact(5, 4));
    test.add_base_case(1, Exp::new_exact(5, 4), Exp::new_exact(5, 4));
    test.add_base_case(2, Exp::new_exact(5, 4), Exp::new_exact(5, 4));
    run_test(test);
}

