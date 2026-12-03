//! false: exit with status 1.
#![no_std]
#![no_main]
use user_lib as _;

#[no_mangle]
pub fn main(_args: &[&str]) -> i32 {
    1
}
