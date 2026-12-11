//! Differential test for `GBInputInfo`.

mod support;

use gb_peripherals::input::{
    GB_INPUT_INFO, GB_KEY_A, GB_KEY_B, GB_KEY_DOWN, GB_KEY_LEFT, GB_KEY_MAX, GB_KEY_RIGHT,
    GB_KEY_SELECT, GB_KEY_START, GB_KEY_UP,
};
use support::InputOracle;

#[test]
fn key_tables_match() {
    assert_eq!(InputOracle::platform(), GB_INPUT_INFO.platform_name);
    assert_eq!(InputOracle::nkeys(), GB_INPUT_INFO.n_keys);
    assert_eq!(GB_INPUT_INFO.n_keys, GB_KEY_MAX);
    assert_eq!(GB_INPUT_INFO.key_id.len(), GB_KEY_MAX);

    for (index, key) in GB_INPUT_INFO.key_id.iter().enumerate().take(GB_KEY_MAX) {
        assert_eq!(&InputOracle::key(index), key);
    }

    assert_eq!(
        GB_INPUT_INFO.key_id,
        &["A", "B", "Select", "Start", "Right", "Left", "Up", "Down"]
    );
    assert_eq!(
        (GB_KEY_A, GB_KEY_B, GB_KEY_SELECT, GB_KEY_START),
        (0, 1, 2, 3)
    );
    assert_eq!(
        (GB_KEY_RIGHT, GB_KEY_LEFT, GB_KEY_UP, GB_KEY_DOWN),
        (4, 5, 6, 7)
    );
}

#[test]
fn hat_bindings_match() {
    let hat = GB_INPUT_INFO.hat;
    assert_eq!((hat.up, hat.right, hat.down, hat.left), InputOracle::hat());
    assert_eq!((hat.up, hat.right, hat.down, hat.left), (6, 4, 7, 5));
}
