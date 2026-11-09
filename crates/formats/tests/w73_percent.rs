use iron_dunes_formats::ini::scan_percent_to_real;

/// `INI::scanPercentToReal` divides by `100.0f` in the source, but the retail
/// compiler emits a multiply by the `Real` reciprocal `0.01f`. The oracle
/// build logs the stock `HealthBonus_Veteran = 120%` as raw bits 0x3F999999
/// (target/retail-traces/366648-team/DebugLogFile_Instance0*.txt); 120 * 0.01f
/// is 0x3F999999, while a true division gives 0x3F99999A.
#[test]
fn percent_scanner_uses_the_retail_reciprocal_multiply() {
    for (token, bits, product) in [
        (b"120%".as_slice(), 0x3F99_9999u32, 120.0 * 0.01),
        (b"80%".as_slice(), 0x3F4C_CCCC, 80.0 * 0.01),
        (b"130%".as_slice(), 0x3FA6_6666, 130.0 * 0.01),
    ] {
        let value = scan_percent_to_real(token).unwrap();
        assert_eq!(value.to_bits(), bits, "{}", String::from_utf8_lossy(token));
        assert_eq!(value, product, "{}", String::from_utf8_lossy(token));
    }
}
