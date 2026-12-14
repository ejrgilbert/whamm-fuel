// Runtime instrumentation for the MAXIMAL program slice.
//
// Contrast with `stitching.mm` (the MINIMAL slice): the min slice only needs to
// know *which branch was taken* at each conditional (one `taken` bit per branch),
// so its runtime job is just `frame_vars.push(taken)`.
//
// The maximal slice instead RE-EXECUTES the control-affecting computation inside
// the generated function. So at runtime we must bundle the actual runtime VALUES
// at each "source" of the slice -- the leaves of the backward slice -- and hand
// them to the generated slice function, which recomputes the path (and its cost).
//
// The sources are exactly the instruction kinds that `CodeGenState::new_max`
// (src/codegen.rs) turns into generated-function parameters:
//   - local.get of a param that influences control   (for_params)
//   - global.get                                      (for_globals)
//   - loads                                           (for_loads)
//   - call results                                    (for_calls)
//   - call_indirect results                           (for_call_indirects)
// In codegen/max.rs `gen_op` replaces each such instruction with `local.get
// <param>`, so the value we push here must equal what that instruction would
// have produced at runtime.

// TODO new bound func/var:
// - app_path
// - frame_vars (.push, .pushn, .popi)
// - libcall()
// - `produced`: the value(s) this instruction just pushed onto the operand stack
//   (needed because the max slice consumes results of loads/calls/gets, not their
//    inputs -- so unlike the README's `arg0` sketch we read the OUTPUT, hence :after)

// NOTES on `frame_vars`:
// - should i make this a list<T> OR a stack<T> type?
// - how do i implement this? boxed vals?? (i've delegated `map` to a Rust library...how would it work here as pushed types change? POLYMORPHIC OPCODES!!)
// - popi!! if this is a Rust function...i'd have to instead loop over i's value and do 'pop' and somehow get the boxed value?? not good.

// This is the library that computes the cost for some program slice (per function).
use whamm_fuel;

// This is the domain-specific implementation of fuel for the host
// if it reaches 0, it does whatever it wants to to handle it.
use fuel;

whamm_fuel.analyze(app_path);
// NOTE: select the MAX-generated module here (cf. gen_slice_min_path in stitching.mm)
var gen_fuel_path: string = whamm_fuel.gen_slice_max_path();

// ---- Bundle the runtime VALUES at each slice source -------------------------
// `instrument_here(fid, opidx)` is true when this exact site feeds the slice.
// We probe :after so the value the instruction produced is available.

wasm:opcode:local.get:after / whamm_fuel.instrument_here(fid, opidx) / {
    // the param value that the max slice will re-consume in place of this local.get
    frame_vars.push(res0);
}
wasm:opcode:global.get:after / whamm_fuel.instrument_here(fid, opidx) / {
    frame_vars.push(res0);
}
wasm:opcode:*load*:after / whamm_fuel.instrument_here(fid, opidx) / {
    frame_vars.push(res0);
}
wasm:opcode:call | call_indirect:after / whamm_fuel.instrument_here(fid, opidx) / {
    // a call may leave several results; push each one the slice depends on
    frame_vars.pushn(num_results);
}

// ---- Invoke the generated slice, identical in shape to stitching.mm ----------
// The generated MAX function accumulates and returns the fuel cost, given the
// bundled source values as arguments.

wasm:loop:back_edge / whamm_fuel.instrument_here(fid, startidx) / {
    // Get the name of the generated slice function for the current loop
    var lib_func: string = whamm_fuel.slice_func_loop(fid, startidx);
    // Get the number of parameters that the current loop's slice function takes
    var num_params: i32 = whamm_fuel.slice_params_loop(fid, startidx);

    var cost: i64 = libcall(gen_fuel_path, lib_func, frame_vars.popi(num_params));
    fuel.consume(cost);
}
// AND loop fallthrough
wasm:func:exit {
    // Get the name of the generated slice function for the current function
    var lib_func: string = whamm_fuel.slice_func(fid);
    // Get the number of parameters that the current function's slice function takes
    var num_params: i32 = whamm_fuel.slice_params(fid);

    var cost: i64 = libcall(gen_fuel_path, lib_func, frame_vars.popi(num_params));
    fuel.consume(cost);
}

// ---- OPEN ISSUE: argument ORDERING ------------------------------------------
// `frame_vars.push(...)` happens in EXECUTION order, but the generated max
// function expects its params in the order (params, globals, loads, calls,
// call_indirects), each sorted by opidx -- see `process_needed_state` /
// `CodeGenState::new_max` in src/codegen.rs. For straight-line slices these
// coincide, but in general they do NOT (e.g. a load whose opidx precedes a
// param-carrying local.get, or values produced across a loop body).
//
// The min slice sidesteps this: it has a single homogeneous source (i32 `taken`),
// so execution order within a region matches what the generated function wants.
// For max we must reconcile one of two ways:
//   (a) at codegen, order the generated function's params in execution order
//       (so popi() lines up), or
//   (b) have the runtime push into typed/opidx-keyed slots rather than a flat
//       stack, and reorder before the libcall.
// This is the main thing to settle before a max-slice e2e will actually work.
