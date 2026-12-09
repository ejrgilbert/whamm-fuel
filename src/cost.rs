//! Fuel cost model for Wasm operators using `wasmtime`'s `OperatorCost`

pub use wasmtime::OperatorCost;
use wirm::wasmparser::Operator;
use wirm::DataType;

/// The profile of an operator whose work depends on a runtime operand.
#[derive(Clone, Copy, Debug)]
pub struct VarCost {
    /// Per-unit charge (per byte / element / page).
    pub charge: u8,
    /// Type of the captured `amount` operand.
    pub amount_ty: DataType,
    /// Index of the `amount` operand among the op's incoming arguments.
    pub arg_num: usize,
}

pub fn variable_surcharge(op: &Operator, op_cost: &OperatorCost) -> Option<VarCost> {
    let v = &op_cost.variable;

    // 0 is ToS (The operand lists in the comments are written bottom -> top.)
    let (surcharge, arg_num) = match op {
        Operator::MemoryCopy { .. } => (v.memory_copy_per_byte, 0), // (dst, src, len)
        Operator::MemoryFill { .. } => (v.memory_fill_per_byte, 0), // (dst, val, len)
        Operator::MemoryInit { .. } => (v.memory_init_per_byte, 0), // (dst, off, len)
        Operator::MemoryGrow { .. } => (v.memory_grow_per_page, 0), // (delta)

        Operator::TableCopy { .. } => (v.table_copy_per_element, 0), // (dst, src, len)
        Operator::TableFill { .. } => (v.table_fill_per_element, 0), // (dst, val, len)
        Operator::TableInit { .. } => (v.table_init_per_element, 0), // (dst, off, len)
        Operator::TableGrow { .. } => (v.table_grow_per_element, 0), // (init, delta)

        Operator::ArrayNew { .. } => (v.array_new_per_element, 0), // (val, len)
        Operator::ArrayNewDefault { .. } => (v.array_new_default_per_element, 0), // (len)
        Operator::ArrayNewData { .. } => (v.array_new_data_per_element, 0), // (off, len)
        Operator::ArrayNewElem { .. } => (v.array_new_elem_per_element, 0), // (off, len)
        Operator::ArrayCopy { .. } => (v.array_copy_per_element, 0), // (dst,di,src,si,len)
        Operator::ArrayFill { .. } => (v.array_fill_per_element, 0), // (arr, i, val, len)
        Operator::ArrayInitData { .. } => (v.array_init_data_per_element, 0), // (arr,i,si,len)
        Operator::ArrayInitElem { .. } => (v.array_init_elem_per_element, 0), // (arr,i,si,len)

        _ => return None,
    };

    if surcharge == 0 {
        return None;
    }
    Some(VarCost {
        amount_ty: DataType::I32,
        charge: surcharge,
        arg_num,
    })
}
