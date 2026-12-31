//! Loaded into Clang (LD_PRELOAD) while alloy checks a group. It isn't used in any build.
//!
//! When Clang has written the code of a function, it looks whether anything in it can throw,
//! and notes if not. Later callers then need no code for an exception. So how a function
//! looks depends on which others came before it, and that differs between a file and a
//! group. The optimizer finds out the same by itself later, in any order. With the answer
//! "yes, it may throw" to every question, no function depends on the ones before.

/// `llvm::Instruction::mayThrow(bool) const`
#[export_name = "_ZNK4llvm11Instruction8mayThrowEb"]
pub extern "C" fn may_throw(_this: *const u8, _phase_one: bool) -> bool {
    true
}
