use crate::analyze::FuncState;
use crate::cfg::{region_owns, Cfg};
use crate::slice::SliceResult;
use crate::utils::is_branching_op;
use wirm::ir::id::FunctionID;
use wirm::wasmparser::Operator;
use wirm::{DataType, Module};

pub(crate) fn reduce_slice(slices: &mut [SliceResult], funcs: &[FuncState], wasm: &Module) {
    for (result, func) in slices.iter_mut().zip(funcs.iter()) {
        let lf = wasm
            .functions
            .unwrap_local(FunctionID(func.fid))
            .unwrap_or_else(|_| panic!("No local function with ID: {}", func.fid));
        let body = lf.body.instructions.get_ops();
        let loops = Cfg::build(body).loops;

        for slice in result.slices.values_mut() {
            // Only reduce instructions this slice owns
            let start = slice.start_instr_idx;
            let end = slice.end_instr_idx;
            for (i, op) in body.iter().enumerate() {
                if !region_owns(start, end, &loops, i) {
                    continue;
                }
                let in_support = slice.instrs_support.contains(&i);
                let (in_min_slice, need_taken) = visit_op(op);
                if in_min_slice && !in_support {
                    slice.min_slice.insert(i);
                }
                if let Some(dt) = need_taken {
                    slice.taken.insert(i, dt);
                }
            }
        }
    }
}

/// Classify an op for the minimal slice
fn visit_op(op: &Operator) -> (bool, Option<DataType>) {
    // If this opcode is in the slice && it's a branching opcode, I want to know if the branch was taken
    let in_min_slice = is_branching_op(op) || matches!(op, Operator::If { .. } | Operator::Return);
    let need_taken = if in_min_slice && is_branching_op(op) && !matches!(op, Operator::Br { .. })
        || matches!(op, Operator::If { .. })
    {
        Some(DataType::I32)
    } else {
        None
    };

    (in_min_slice, need_taken)
}
