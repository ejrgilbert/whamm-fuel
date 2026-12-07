use wirm::{Module, Opcode};
use wirm::ir::function::FunctionBuilder;
use wirm::ir::id::LocalID;
use wirm::opcode::Inject;
use wirm::wasmparser::Operator;
use crate::analyze::FuncState;
use crate::codegen::{codegen, handle_reqs, CodeGenResult, CodeGenState};
use crate::config::CompType;
use crate::cost::OperatorCost;
use crate::slice::{Slice, SliceResult};

pub fn codegen_min<'a, 'b>(ty: &CompType, slices: &mut [SliceResult], funcs: &[FuncState], op_cost: &OperatorCost, wasm: &Module<'a>, gen_wasm: &mut Module<'b>) -> CodeGenResult where 'a : 'b {
    codegen(ty, slices, CodeGenState::new_min, in_min_slice, gen_op, op_cost, funcs, wasm, gen_wasm)
}

fn in_min_slice(instr_idx: usize, slice: &Slice) -> bool {
    slice.min_slice.contains(&instr_idx)
}

// Translate instructions into `local.get` on parameter representing that state! (if necessary)
fn gen_op<'a, 'b>(opidx: usize, op: &Operator<'a>, fuel: &LocalID, gen_state: &CodeGenState, func: &mut FunctionBuilder<'b>) where 'a : 'b {
    if handle_reqs(gen_state.for_taken.get(&opidx), func) {
    }

    if let Operator::Return = op {
        func.local_get(*fuel);
    }
    func.inject(op.clone());
}
