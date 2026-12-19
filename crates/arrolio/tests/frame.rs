use arrolio::frame::Frame;

#[test]
fn new_frame_starts_unconsumed_with_full_remaining_height() {
    let frame = Frame::new(10.0, 20.0, 300.0, 100.0);
    assert_eq!(frame.x, 10.0);
    assert_eq!(frame.y, 20.0);
    assert_eq!(frame.width, 300.0);
    assert_eq!(frame.height, 100.0);
    assert_eq!(frame.consumed, 0.0);
    assert_eq!(frame.remaining_height(), 100.0);
    assert!(!frame.is_full());
    assert_eq!(frame.cursor_y(), 120.0);
}

#[test]
fn consume_advances_cursor_and_ignores_non_positive_values() {
    let mut frame = Frame::new(0.0, 10.0, 100.0, 50.0);
    frame.consume(12.5);
    assert_eq!(frame.consumed, 12.5);
    assert_eq!(frame.remaining_height(), 37.5);
    assert_eq!(frame.cursor_y(), 47.5);

    frame.consume(0.0);
    frame.consume(-5.0);
    frame.consume(f64::NAN);
    assert_eq!(frame.consumed, 12.5);

    frame.consume(10.0).consume(2.5);
    assert_eq!(frame.consumed, 25.0);
}

#[test]
fn is_full_when_remaining_height_is_half_a_point_or_less() {
    let mut frame = Frame::new(0.0, 0.0, 100.0, 20.0);
    frame.consume(19.5);
    assert_eq!(frame.remaining_height(), 0.5);
    assert!(frame.is_full());

    let mut not_full = Frame::new(0.0, 0.0, 100.0, 20.0);
    not_full.consume(19.49);
    assert!(!not_full.is_full());

    let mut over = Frame::new(0.0, 0.0, 100.0, 20.0);
    over.consume(30.0);
    assert!(over.is_full());
    assert!(over.remaining_height() < 0.0);
}

#[test]
fn clone_empty_resets_consumed_but_keeps_geometry() {
    let mut frame = Frame::new(5.0, 6.0, 7.0, 8.0);
    frame.consume(3.0);
    let empty = frame.clone_empty();
    assert_eq!(empty.x, 5.0);
    assert_eq!(empty.y, 6.0);
    assert_eq!(empty.width, 7.0);
    assert_eq!(empty.height, 8.0);
    assert_eq!(empty.consumed, 0.0);
    // The original is unchanged.
    assert_eq!(frame.consumed, 3.0);
}

#[test]
fn with_consumed_initializes_consumed_height() {
    let frame = Frame::new(0.0, 0.0, 100.0, 100.0).with_consumed(40.0);
    assert_eq!(frame.consumed, 40.0);
    assert_eq!(frame.remaining_height(), 60.0);
    assert_eq!(frame.cursor_y(), 60.0);
}
