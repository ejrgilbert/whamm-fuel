(module
  (memory $memory 1)

  ;; func 0: `memory.size` result feeds control (mirrors loads.wat with a
  ;; memory-structural op in place of the load).
  (func (param $num i32) (result i32)
    (block $1
        memory.size
        br_if $1
        i32.const 3
        return
    )
    i32.const 4
  )

  ;; func 1: `memory.grow` result feeds control. The grow delta is computed
  ;; from the parameter; grow is parameterized as an opaque source, so the
  ;; delta computation is not part of the slice.
  (func (param $delta i32) (result i32)
    (block $1
        local.get $delta
        memory.grow
        br_if $1
        i32.const 7
        return
    )
    i32.const 8
  )

  (func (export "_start")
    i32.const 1
    call 0
    drop
    i32.const 1
    call 1
    drop
  )
)
