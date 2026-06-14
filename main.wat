(module
  (import "env" "write" (func $write (param i32)))
  (func $main (export "main") (local i32 i32 i32 i32)
    i32.const 0
    local.set 0
    i32.const 0
    local.set 1
    i32.const 2
    i32.const 3
    i32.const 4
    i32.mul
    i32.add
    local.set 1
    i32.const 0
    local.set 0
    i32.const 5
    local.set 2
    i32.const 0
    local.set 3
    block $do_break_0
    loop $do_cont_0
      local.get 3
      local.get 2
      i32.ge_s
      br_if $do_break_0
      local.get 3
      i32.const 1
      i32.add
      local.set 3
      local.get 0
      local.get 3
      i32.add
      local.set 0
      br $do_cont_0
    end
    end
    local.get 0
    call $write
    local.get 1
    call $write
  )
)
