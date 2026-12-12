use super::{OUTPUT_BUFFER_BYTES, abbreviated_output, collect_output};
use std::io::{self, Cursor, Read};

#[test]
fn collection_is_bounded_and_keeps_the_exact_tail() {
    let output = collect_output(io::repeat(b'x').take(10_000_000).chain(Cursor::new(b"end")));
    assert_eq!(output.bytes.len(), OUTPUT_BUFFER_BYTES);
    assert!(output.bytes.capacity() <= OUTPUT_BUFFER_BYTES);
    assert!(output.truncated);
    assert!(output.text().ends_with("end"));
}

#[test]
fn truncated_unicode_starts_at_a_complete_character_and_marks_omission() {
    let output = collect_output(Cursor::new("가".repeat(10_000).into_bytes()));
    assert_eq!(output.bytes.len(), OUTPUT_BUFFER_BYTES);
    assert!(!output.text().contains('\u{fffd}'));
    let rendered = abbreviated_output(&output, &collect_output(Cursor::new(b"error-tail")));
    assert!(rendered.starts_with("…출력 앞부분 생략…\n"));
    assert!(rendered.ends_with("error-tail"));
    assert!(rendered.chars().count() < 4_100);
}

#[test]
fn small_and_exact_capacity_outputs_are_not_marked_truncated() {
    for size in [0, 42, OUTPUT_BUFFER_BYTES] {
        let output = collect_output(io::repeat(b'a').take(size as u64));
        assert_eq!(output.bytes.len(), size);
        assert!(!output.truncated);
    }
    let stdout = collect_output(Cursor::new(b"stdout\n"));
    let stderr = collect_output(Cursor::new(b"stderr\n"));
    assert_eq!(abbreviated_output(&stdout, &stderr), "stdout\nstderr");
}

#[test]
fn masks_each_pipe_before_tail_shortening() {
    let stdout = collect_output(Cursor::new(b"TOKEN=private-token"));
    let stderr = collect_output(Cursor::new(b"https://user:private-password@host.example\n"));
    let rendered = abbreviated_output(&stdout, &stderr);
    assert!(!rendered.contains("private-token"));
    assert!(!rendered.contains("private-password"));
    assert!(rendered.contains("host.example"));
}

#[test]
fn truncated_first_line_does_not_expose_an_unlabelled_secret_suffix() {
    let text = format!("TOKEN={}\nnormal error", "private".repeat(4_000));
    let stdout = collect_output(Cursor::new(text.into_bytes()));
    let rendered = abbreviated_output(&stdout, &collect_output(Cursor::new(b"")));
    assert!(!rendered.contains("private"));
    assert!(rendered.contains("normal error"));
}
