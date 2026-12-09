use crate::analyze::FuncState;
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

        for slice in result.slices.values_mut() {
            // Reduce the max slice into the min slice
            for &i in &slice.max_slice {
                let (in_min_slice, need_taken) = visit_op(&body[i]);
                if in_min_slice {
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
