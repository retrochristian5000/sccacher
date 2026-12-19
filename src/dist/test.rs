#[test]
fn test_worker_exit_code_is_not_a_local_signal() {
    use super::ProcessOutput;
    use std::process::Output;

    for (wire_code, expected) in [(0, 0), (1, 1), (11, 11), (255, 255), (256, 1), (-1, 1)] {
        let worker = ProcessOutput::fake_output(wire_code, b"stdout".to_vec(), b"stderr".to_vec());
        let wire = bincode::serialize(&worker).unwrap();
        let result: Output = bincode::deserialize::<ProcessOutput>(&wire).unwrap().into();
        assert_eq!(result.status.code(), Some(expected));
        assert_eq!(result.stdout, b"stdout");
        assert_eq!(result.stderr, b"stderr");
    }
}
