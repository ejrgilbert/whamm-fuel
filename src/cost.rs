//! Fuel cost model for Wasm operators using `wasmtime`'s `OperatorCost`

pub use wasmtime::OperatorCost;
use wirm::wasmparser::Operator;

/// The per-unit (per-byte / per-element / per-page) surcharge an operator incurs
/// on top of its flat [`OperatorCost::cost`], for operators whose work depends on
/// a runtime operand.
pub fn variable_surcharge(op: &Operator, op_cost: &OperatorCost) -> Option<u8> {
    let amt = match op {
        Operator::MemoryCopy { .. } => op_cost.variable.memory_copy_per_byte,
        Operator::MemoryFill { .. } => op_cost.variable.memory_fill_per_byte,
        Operator::MemoryInit { .. } => op_cost.variable.memory_init_per_byte,
        Operator::MemoryGrow { .. } => op_cost.variable.memory_grow_per_page,
        
        Operator::TableCopy { .. } => op_cost.variable.table_copy_per_element,
        Operator::TableFill { .. } => op_cost.variable.table_fill_per_element,
        Operator::TableInit { .. } => op_cost.variable.table_init_per_element,
        Operator::TableGrow { .. } => op_cost.variable.table_grow_per_element,
        
        Operator::ArrayNew { .. } => op_cost.variable.array_new_per_element,
        Operator::ArrayNewDefault { .. } => op_cost.variable.array_new_default_per_element,
        Operator::ArrayNewData { .. } => op_cost.variable.array_new_data_per_element,
        Operator::ArrayNewElem { .. } => op_cost.variable.array_new_elem_per_element,
        Operator::ArrayCopy { .. } => op_cost.variable.array_copy_per_element,
        Operator::ArrayFill { .. } => op_cost.variable.array_fill_per_element,
        Operator::ArrayInitData { .. } => op_cost.variable.array_init_data_per_element,
        Operator::ArrayInitElem { .. } => op_cost.variable.array_init_elem_per_element,
        
        _ => return None,
    };
    
    Some(amt)
}
