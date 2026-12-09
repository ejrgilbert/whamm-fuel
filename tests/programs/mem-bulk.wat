(module
  (memory $memory 1)
  (data $d "hello world")

  ;; func 0: memory.copy — variable surcharge on the byte-count (3rd) operand.
  (func (param $len i32)
    i32.const 0    ;; dst
    i32.const 4    ;; src
    local.get $len ;; len (drives the variable cost)
    memory.copy)

  ;; func 1: memory.fill — variable surcharge on the byte count.
  (func (param $len i32)
    i32.const 0    ;; dst
    i32.const 0    ;; val
    local.get $len ;; len
    memory.fill)

  ;; func 2: memory.init — variable surcharge on the byte count.
  (func (param $len i32)
    i32.const 0    ;; dst
    i32.const 0    ;; src offset into data segment
    local.get $len ;; len
    memory.init $d)

  ;; entry point: exercise each bulk-memory func with a fixed length
  (func (export "_start")
    i32.const 4
    call 0
    i32.const 4
    call 1
    i32.const 4
    call 2))
