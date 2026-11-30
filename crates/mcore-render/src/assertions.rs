use crate::AudioAnalysis;

pub struct Assertion {
    pub line: usize,
    pub metric: String,
    pub op: String,
    pub expected: f64,
}
impl Assertion {
    pub fn evaluate(&self, actual: Option<f64>) -> bool {
        actual.is_some_and(|v| match self.op.as_str() {
            "<=" => v <= self.expected,
            ">=" => v >= self.expected,
            "<" => v < self.expected,
            ">" => v > self.expected,
            "==" => v == self.expected,
            "!=" => v != self.expected,
            _ => false,
        })
    }
}
pub fn parse_assertions(text: &str) -> Result<Vec<Assertion>, String> {
    let mut result = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let fields: Vec<_> = line
            .split('#')
            .next()
            .unwrap_or("")
            .split_whitespace()
            .collect();
        if fields.is_empty() {
            continue;
        }
        let ["assert", metric, op, value] = fields.as_slice() else {
            return Err(format!(
                "assertions.mcore:{}: expected assert METRIC OP NUMBER",
                i + 1
            ));
        };
        if !AudioAnalysis::METRICS.contains(metric)
            || !["<=", ">=", "<", ">", "==", "!="].contains(op)
        {
            return Err(format!(
                "assertions.mcore:{}: unknown metric or comparison",
                i + 1
            ));
        }
        let expected = value
            .parse::<f64>()
            .map_err(|_| format!("assertions.mcore:{}: invalid number", i + 1))?;
        if !expected.is_finite() || result.len() >= 64 {
            return Err(format!(
                "assertions.mcore:{}: nonfinite threshold or more than 64 assertions",
                i + 1
            ));
        }
        result.push(Assertion {
            line: i + 1,
            metric: (*metric).to_owned(),
            op: (*op).to_owned(),
            expected,
        });
    }
    if result.is_empty() {
        return Err("assertions.mcore has no assertions".into());
    }
    Ok(result)
}
