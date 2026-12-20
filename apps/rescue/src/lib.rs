//! Titos' rescue screen (`titos-rescue`): `system/titos.sh` shows it instead of the Amazon UI
//! when Titos crashed 3 times within a minute. It says what happened and offers a way out;
//! the choice is its exit code ([`Choice::code`]), which titos.sh acts on.

pub mod app;
