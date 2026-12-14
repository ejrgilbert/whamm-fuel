(module
    (global $fuel (mut i64) (i64.const 0))

    (func $fill (export "fill") (param $amt i64)
        (local $old i64)
        (local $new i64)

        ;; Reject negative amounts
        (if (i64.lt_s (local.get $amt) (i64.const 0))
            (then (call $oof))
        )

        (local.set $old (global.get $fuel))

        ;; Perform wrapping addition
        (local.set $new
            (i64.add
                (local.get $old)
                (local.get $amt)
            )
        )

        ;; Check for signed overflow
        (if (i64.lt_s (local.get $new) (local.get $old))
            (then (call $oof))
        )

        (global.set $fuel (local.get $new))
    )

    (func $burn (export "burn") (param $amt i64)
        ;; Reject negative amounts
        (if (i64.lt_s (local.get $amt) (i64.const 0))
            (then (call $oof))
        )

        ;; Check for underflow
        (if (i64.lt_s (global.get $fuel) (local.get $amt))
            (then (call $oof))
        )

        (global.set $fuel
            (i64.sub
                (global.get $fuel)
                (local.get $amt)
            )
        )

        ;; Zero fuel is not allowed
        (if (i64.le_s (global.get $fuel) (i64.const 0))
            (then (call $oof))
        )
    )

    (tag $fuel_error)

    (func $oof
        throw $fuel_error
    )
)