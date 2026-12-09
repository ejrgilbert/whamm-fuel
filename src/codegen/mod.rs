use crate::analyze::FuncState;
use crate::config::CompType;
use crate::cost::{variable_surcharge, OperatorCost};
use crate::slice::{Slice, SliceResult};
use crate::utils::is_branching_op;
use std::collections::HashMap;
use wirm::ir::function::FunctionBuilder;
use wirm::ir::id::{FunctionID, LocalID};
use wirm::ir::types::BlockType;
use wirm::module_builder::AddLocal;
use wirm::opcode::Inject;
use wirm::wasmparser::Operator;
use wirm::{DataType, Module, Opcode};

mod profile;
pub(crate) mod whamm;

pub(crate) use profile::{CodeGenState, Splice};
pub use profile::{GeneratedFunc, InvokeSite, ProfileParam};

pub fn codegen_max<'a, 'b>(
    ty: &CompType,
    slices: &mut [SliceResult],
    funcs: &[FuncState],
    op_cost: &OperatorCost,
    func_activation_cost: i64,
    wasm: &Module<'a>,
    gen_wasm: &mut Module<'b>,
) -> CodeGenResult
where
    'a: 'b,
{
    codegen(
        ty,
        SliceVariant::Max,
        slices,
        op_cost,
        func_activation_cost,
        funcs,
        wasm,
        gen_wasm,
    )
}
pub fn codegen_min<'a, 'b>(
    ty: &CompType,
    slices: &mut [SliceResult],
    funcs: &[FuncState],
    op_cost: &OperatorCost,
    func_activation_cost: i64,
    wasm: &Module<'a>,
    gen_wasm: &mut Module<'b>,
) -> CodeGenResult
where
    'a: 'b,
{
    codegen(
        ty,
        SliceVariant::Min,
        slices,
        op_cost,
        func_activation_cost,
        funcs,
        wasm,
        gen_wasm,
    )
}

/// Which backward slice we're generating
#[derive(Clone, Copy)]
pub(crate) enum SliceVariant {
    Max,
    Min,
}
impl SliceVariant {
    /// The requested-state profile (and its param types) for this variant.
    /// `body` is the original function's body
    fn requested_state(self, slice: &Slice, body: &[Operator]) -> (CodeGenState, Vec<DataType>) {
        match self {
            SliceVariant::Max => CodeGenState::new_max(slice, body),
            SliceVariant::Min => CodeGenState::new_min(slice, body),
        }
    }
    /// Whether instruction `i` is part of this variant's slice.
    fn includes(self, i: usize, slice: &Slice) -> bool {
        match self {
            SliceVariant::Max => slice.max_slice.contains(&i),
            SliceVariant::Min => slice.min_slice.contains(&i),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn codegen<'a, 'b>(
    ty: &CompType,
    variant: SliceVariant,
    slices: &mut [SliceResult],
    op_cost: &OperatorCost,
    func_activation_cost: i64,
    funcs: &[FuncState],
    wasm: &Module<'a>,
    gen_wasm: &mut Module<'b>,
) -> CodeGenResult
where
    'a: 'b,
{
    let mut func_map = HashMap::new();
    // maps from `instr_idx` -> cost of block
    let mut cost_maps = Vec::new();
    for (func_slices, func) in slices.iter_mut().zip(funcs.iter()) {
        // We're going to have one instance of cost_map per function because it's tied to the
        // ORIGINAL function, not the generated functions (there can be many per original function
        // due to how we handle `loop` blocks.
        let mut cost_map = HashMap::new();
        let lf = wasm
            .functions
            .unwrap_local(FunctionID(func.fid))
            .unwrap_or_else(|_| panic!("No local function with ID: {}", func.fid));

        let body = &lf.body.instructions;

        let generated_funcs = gen_from_slices(
            func.fid,
            body.get_ops(),
            func_slices,
            variant,
            op_cost,
            func_activation_cost,
            &mut cost_map,
            ty,
            gen_wasm,
        );
        func_map.insert(func.fid, generated_funcs);

        cost_maps.push(cost_map);
    }

    CodeGenResult {
        cost_maps,
        func_map,
    }
}

#[allow(clippy::too_many_arguments)]
fn gen_from_slices<'a, 'b>(
    orig_fid: u32,
    body: &[Operator<'a>],
    func_slices: &SliceResult,
    variant: SliceVariant,
    op_cost: &OperatorCost,
    func_activation_cost: i64,
    cost_map: &mut HashMap<usize, i64>,
    ty: &CompType,
    gen_wasm: &mut Module<'b>,
) -> Vec<GeneratedFunc>
where
    'a: 'b,
{
    let mut generated_funcs = vec![];

    // One generated function per slice, in ascending start order so exports are
    // deterministic (whole-function slice first, then each loop).
    let mut starts: Vec<usize> = func_slices.slices.keys().copied().collect();
    starts.sort();
    for start in starts {
        let slice = &func_slices.slices[&start];
        gen_func(
            &slice.spec_name,
            cost_map,
            orig_fid,
            body,
            slice,
            variant,
            op_cost,
            func_activation_cost,
            func_slices,
            ty,
            gen_wasm,
            &mut generated_funcs,
        );
    }

    generated_funcs
}

#[allow(clippy::too_many_arguments)]
fn gen_func<'a, 'b>(
    spec_name: &str,
    cost_map: &mut HashMap<usize, i64>,
    orig_fid: u32,
    body: &[Operator<'a>],
    slice: &Slice,
    variant: SliceVariant,
    op_cost: &OperatorCost,
    func_activation_cost: i64,
    func_slices: &SliceResult,
    ty: &CompType,
    gen_wasm: &mut Module<'b>,
    generated_funcs: &mut Vec<GeneratedFunc>,
) where
    'a: 'b,
{
    let (mut state, used_params) = variant.requested_state(slice, body); // one instance of state per function!
    let fuel_ty = DataType::I64;
    let mut new_func = FunctionBuilder::new(&used_params, &[fuel_ty]);
    let fuel = new_func.add_local(fuel_ty);

    // Wrap the function with a block/end to simplify handling of branching from a function
    // (through br depth rather than return opcode)
    // new_func.block(BlockType::Type(fuel_ty));
    new_func.block(BlockType::Empty);

    // There's also a base cost per function activation (skip on the nested loops though)
    if slice.loop_info.is_none() {
        state.add_cost(func_activation_cost);
    }

    // Walk this slice's region `[start, end)` over the full body. A nested loop keeps its
    // own generated function, so when we reach its body (keyed in `slices` by its start)
    // we jump past it entirely.
    let start = slice.start_instr_idx;
    let end = slice.end_instr_idx;
    let mut i = start;
    while i < end {
        if i != start {
            if let Some(subslice) = func_slices.slices.get(&i) {
                i = subslice.end_instr_idx + 1; // skip the nested loop body and its `End`
                continue;
            }
        }

        let op = &body[i];

        let in_slice = variant.includes(i, slice);
        let in_support = slice.instrs_support.contains(&i);
        let do_fuel_before =
            calc_op_cost(in_slice | in_support, i == end - 1, op, op_cost, &mut state);

        if do_fuel_before {
            // Generate the fuel decrement
            let cost = state.curr_cost();
            gen_fuel_comp(&fuel, ty, &mut state, &mut new_func);
            state.reset_cost();
            cost_map.insert(i, cost);
        }
        emit_var_cost(i, op, op_cost, &fuel, &state, &mut new_func);

        if in_slice | in_support {
            // Splice captured state and/or the opcode into the generated function.
            gen_op(i, op, &fuel, &state, &mut new_func);
        }
        i += 1;
    }
    // END the added, wrapping block (see above)
    new_func.end();
    // return the fuel count
    new_func.local_get(fuel);

    // add the function to the `gen_wasm` and save the fid mapping
    let new_fid = new_func.finish_module(gen_wasm);

    // Export the function so it can be called externally
    // Gets named tyN, where:
    // - ty is the name of the type of gas calculation (exact or approximate)
    // - N is the original function's ID
    let fname = format!("{}{}{}", ty, orig_fid, spec_name);
    gen_wasm.exports.add_export_func(fname.clone(), *new_fid);
    state.fid = orig_fid;
    state.gen_fid = *new_fid;
    state.fname = fname.clone();

    generated_funcs.push(GeneratedFunc::from(state));
}

/// Returns: (should_include, do_fuel_before)
/// - support_opcode: whether this opcode should be included in the generated function.
/// - do_fuel_before: whether we should compute the fuel implications at this location
///   (before emitting this opcode).
fn calc_op_cost(
    is_in_slice: bool,
    at_func_end: bool,
    op: &Operator,
    op_cost: &OperatorCost,
    state: &mut CodeGenState,
) -> bool {
    state.add_cost(op_cost.cost(op));

    let is_cf = is_branching_op(op)
        || matches!(
            op,
            Operator::If {..} |
        // block
        Operator::Else | Operator::End |
        // control opcodes
        Operator::Return
        );

    if (is_cf && is_in_slice) || at_func_end {
        // If we're at a control flow opcode in the computed slice OR
        // we're at the end of the function -> we need to insert logic that
        // decrements the fuel (right before this instr)
        true
    } else {
        false
    }
}

fn gen_fuel_comp(
    fuel: &LocalID,
    ty: &CompType,
    state: &mut CodeGenState,
    func: &mut FunctionBuilder,
) {
    match ty {
        CompType::Exact => gen_fuel_comp_exact(fuel, state, func),
        CompType::Approx => gen_fuel_comp_approx(fuel, state, func),
    }
}

fn gen_fuel_comp_exact(fuel: &LocalID, state: &mut CodeGenState, func: &mut FunctionBuilder) {
    if state.curr_cost() > 0 {
        func.local_get(*fuel);
        func.i64_const(state.curr_cost());
        func.i64_add();
        func.local_set(*fuel);
    }
}

fn gen_fuel_comp_approx(_fuel: &LocalID, _state: &mut CodeGenState, _func: &mut FunctionBuilder) {
    // TODO
    todo!()
}

pub struct CodeGenResult {
    /// The instr_idx and the cost calculation to insert at that location!
    pub cost_maps: Vec<HashMap<usize, i64>>,
    /// We can generate 1->many functions per original function
    pub func_map: HashMap<u32, Vec<GeneratedFunc>>,
}

/// Weave captured state and/or the opcode into the generated function
fn gen_op<'a, 'b>(
    opidx: usize,
    op: &Operator<'a>,
    fuel: &LocalID,
    state: &CodeGenState,
    func: &mut FunctionBuilder<'b>,
) where
    'a: 'b,
{
    match state.splice_at(opidx) {
        Splice::Replace(slots) => {
            for slot in slots {
                func.local_get(LocalID(slot));
            }
        }
        Splice::Precede(slots) => {
            for slot in slots {
                func.local_get(LocalID(slot));
            }
            emit_op(op, fuel, func);
        }
        Splice::Keep => emit_op(op, fuel, func),
    }
}

fn emit_op<'a, 'b>(op: &Operator<'a>, fuel: &LocalID, func: &mut FunctionBuilder<'b>)
where
    'a: 'b,
{
    if let Operator::Return = op {
        // make sure the fuel cost is on the stack before a `return`
        func.local_get(*fuel);
    }
    func.inject(op.clone());
}

/// If `opidx` is a variable-cost op, emit that fuel calculation. Returns whether anything was emitted.
pub(crate) fn emit_var_cost<'a>(
    opidx: usize,
    op: &Operator,
    op_cost: &OperatorCost,
    fuel: &LocalID,
    gen_state: &CodeGenState,
    func: &mut FunctionBuilder<'a>,
) -> bool {
    let Some(slot) = gen_state.var_cost_slot(opidx) else {
        return false;
    };
    let surcharge = variable_surcharge(op, op_cost)
        .expect("op in var_cost must have a variable surcharge")
        .charge as i64;

    // fuel += surcharge * amount
    func.local_get(*fuel);
    func.local_get(LocalID(slot));
    func.i64_extend_i32_u();
    func.i64_const(surcharge);
    func.i64_mul();
    func.i64_add();
    func.local_set(*fuel);
    true
}
