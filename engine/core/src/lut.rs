//! Reads `.cube` colour files.

use anyhow::{bail, Context, Result};

/// Edge size and RGBA values, red fastest.
pub fn parse(text: &str) -> Result<(u32, Vec<f32>)> {
    let mut n = 0u32;
    let mut v = Vec::new();
    let (mut lo, mut hi) = ([0.0f32; 3], [1.0f32; 3]);
    for (k, line) in text.lines().enumerate() {
        let w: Vec<&str> = line.split('#').next().unwrap().split_whitespace().collect();
        let nums = |w: &[&str]| -> Result<[f32; 3]> {
            let x: Vec<f32> = w.iter().map(|s| s.parse()).collect::<Result<_, _>>().with_context(|| format!("line {} of the colour file is not a number", k + 1))?;
            x.try_into().ok().with_context(|| format!("line {} of the colour file needs three numbers", k + 1))
        };
        match w.first() {
            None | Some(&"TITLE") => {}
            Some(&"LUT_3D_SIZE") => n = w.get(1).and_then(|s| s.parse().ok()).context("the colour file has no size")?,
            Some(&"LUT_1D_SIZE") => bail!("This colour file is one-dimensional. A 3D .cube file is needed."),
            Some(&"DOMAIN_MIN") => lo = nums(&w[1..])?,
            Some(&"DOMAIN_MAX") => hi = nums(&w[1..])?,
            Some(s) if s.starts_with(|c: char| c.is_ascii_alphabetic()) => {}
            _ => {
                let c = nums(&w)?;
                v.extend([c[0], c[1], c[2], 1.0]);
            }
        }
    }
    if !(2..=129).contains(&n) || v.len() != (n * n * n * 4) as usize {
        bail!("The colour file is incomplete.");
    }
    if lo != [0.0; 3] || hi != [1.0; 3] {
        bail!("This colour file expects an unusual input range and is not supported.");
    }
    Ok((n, v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_rejects() {
        let mut s = String::from("TITLE \"x\"\n# c\nLUT_3D_SIZE 2\n");
        (0..8).for_each(|i| s += &format!("{} {} {}\n", i & 1, i >> 1 & 1, i >> 2));
        let (n, v) = parse(&s).unwrap();
        assert_eq!((n, v.len(), v[4]), (2, 32, 1.0));
        assert!(parse("LUT_3D_SIZE 2\n0 0 0\n").is_err());
        assert!(parse("LUT_3D_SIZE 2\n0 zero 0\n").unwrap_err().to_string().contains("line 2"));
    }
}
