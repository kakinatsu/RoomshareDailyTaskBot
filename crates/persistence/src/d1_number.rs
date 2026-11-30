use num_traits::ToPrimitive;
use roomshare_application::error::StorageError;

pub(crate) fn safe_integer(value: impl Into<i128>) -> Result<f64, StorageError> {
    let value = value.into();
    // D1 は BigInt を受け取れず、Number の安全な整数範囲は ±(2^53−1)。
    const MAX_SAFE_INTEGER: i128 = 9_007_199_254_740_991;
    if !(-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(&value) {
        return Err(StorageError::WriteStartFailed);
    }
    value.to_f64().ok_or(StorageError::WriteStartFailed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 符号なし整数は2の53乗未満を同じ値で渡す() {
        for (input, expected) in [
            (0_u64, Ok(0.0)),
            (1, Ok(1.0)),
            (9_007_199_254_740_990, Ok(9_007_199_254_740_990.0)),
            (9_007_199_254_740_991, Ok(9_007_199_254_740_991.0)),
        ] {
            assert_eq!(safe_integer(input), expected, "input={input}");
        }
    }

    #[test]
    fn 符号なし整数は2の53乗ちょうどから保存エラーで拒む() {
        for (input, expected) in [
            (
                9_007_199_254_740_992_u64,
                Err(StorageError::WriteStartFailed),
            ),
            (9_007_199_254_740_993, Err(StorageError::WriteStartFailed)),
            (u64::MAX, Err(StorageError::WriteStartFailed)),
        ] {
            assert_eq!(safe_integer(input), expected, "input={input}");
        }
    }

    #[test]
    fn 符号付き整数は正負の安全な上限まで同じ値で渡す() {
        for (input, expected) in [
            (-9_007_199_254_740_991_i64, Ok(-9_007_199_254_740_991.0)),
            (-9_007_199_254_740_990, Ok(-9_007_199_254_740_990.0)),
            (-1, Ok(-1.0)),
            (0, Ok(0.0)),
            (1, Ok(1.0)),
            (9_007_199_254_740_991, Ok(9_007_199_254_740_991.0)),
        ] {
            assert_eq!(safe_integer(input), expected, "input={input}");
        }
    }

    #[test]
    fn 符号付き整数は正負の2の53乗ちょうどから保存エラーで拒む() {
        for (input, expected) in [
            (
                -9_007_199_254_740_992_i64,
                Err(StorageError::WriteStartFailed),
            ),
            (-9_007_199_254_740_993, Err(StorageError::WriteStartFailed)),
            (9_007_199_254_740_992, Err(StorageError::WriteStartFailed)),
            (9_007_199_254_740_993, Err(StorageError::WriteStartFailed)),
            (i64::MIN, Err(StorageError::WriteStartFailed)),
            (i64::MAX, Err(StorageError::WriteStartFailed)),
        ] {
            assert_eq!(safe_integer(input), expected, "input={input}");
        }
    }
}
