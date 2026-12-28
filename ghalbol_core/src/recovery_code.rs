//! The recovery code: the private key and its algorithm in a form that can be written down and typed
//! again. It opens the account, and every copy of it, without the password. `docs/IDENTITY.md`.
//!
//! 60 signs in four lines of 15. A line is 14 signs of content and one that checks the line, so a
//! mistake can be named by its line. The content is 4 bits for the algorithm, the 32 bytes of the
//! private key and 20 bits of a checksum over both.

use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::{DecryptedIdentity, IdentityAlgorithm};

/// Without I, L, O and U, which are read as other signs (Crockford's Base32).
const SIGNS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const LINES: usize = 4;
const LINE: usize = 15;
const GROUP: usize = 5;
const ALL: usize = LINES * LINE;
/// Far more than anyone types; the rest is not a code.
const MAX_TYPED: usize = 4096;
const CHECK_LABEL: &[u8] = b"ghalbol.recovery.v1";

/// Position in the list is the number in the code: never reorder.
const ALGORITHMS: [IdentityAlgorithm; 3] =
    [IdentityAlgorithm::Secp256k1, IdentityAlgorithm::Ed25519, IdentityAlgorithm::EcdsaP256];

/// The zero of each script that has digits of its own; one to nine follow it.
const ZEROS: [char; 20] = [
    '٠', '۰', '߀', '०', '০', '੦', '૦', '୦', '௦', '౦', '೦', '൦', '෦', '๐', '໐', '༠', '၀', '០', '᱐', '０',
];

/// Pairs that are taken for each other, above all in handwriting.
const ALIKE: [(u8, u8); 20] = [
    (b'0', b'D'), (b'0', b'Q'), (b'0', b'6'), (b'1', b'7'), (b'1', b'J'), (b'2', b'Z'), (b'3', b'8'), (b'4', b'9'),
    (b'5', b'S'), (b'6', b'G'), (b'8', b'B'), (b'C', b'G'), (b'E', b'F'), (b'H', b'N'), (b'K', b'X'), (b'M', b'N'),
    (b'P', b'R'), (b'V', b'W'), (b'V', b'Y'), (b'7', b'T'),
];

/// Sign that makes a line right: a sum over GF(32) in which every place counts differently, so one
/// wrong sign or two that changed places always show. It starts with the number of the line, so a line in the place of another shows as well, and a missing line can be named.
fn line_check(line: usize, content: &[u8]) -> u8 {
    // Horner's rule with x as the factor, modulo x⁵ + x² + 1.
    content.iter().fold(line as u8 + 1, |sum, sign| times_x(sum ^ sign))
}

fn times_x(value: u8) -> u8 {
    let up = value << 1;
    if up & 32 == 0 { up } else { up ^ 0b10_0101 }
}

fn checksum(algorithm: u8, secret: &[u8]) -> [u8; 3] {
    let hash = Sha256::new().chain_update(CHECK_LABEL).chain_update([algorithm]).chain_update(secret).finalize();
    [hash[0], hash[1], hash[2] & 0xF0]
}

/// The code of an account, four lines of three groups.
pub(crate) fn write(identity: &DecryptedIdentity) -> Result<Zeroizing<String>, String> {
    let hex = Zeroizing::new(crate::secret_key_hex_from_identity(identity));
    let secret = Zeroizing::new(hex::decode(hex.as_bytes()).map_err(|e| e.to_string())?);
    let algorithm = ALGORITHMS.iter().position(|a| *a == identity.algorithm()).ok_or("no code for this algorithm")? as u8;
    if secret.len() != 32 {
        return Err("no code for a key of this length".into());
    }
    let mut bits = Zeroizing::new(Vec::with_capacity(280));
    let mut push = |value: u8, from: u8| (0..from).rev().for_each(|bit| bits.push(value >> bit & 1));
    push(algorithm, 4);
    secret.iter().for_each(|byte| push(*byte, 8));
    let [a, b, c] = checksum(algorithm, &secret);
    push(a, 8);
    push(b, 8);
    push(c >> 4, 4);
    let content = Zeroizing::new(bits.chunks(5).map(|five| five.iter().fold(0, |v, bit| v << 1 | bit)).collect::<Vec<u8>>());
    let mut signs = Zeroizing::new(Vec::with_capacity(ALL));
    for (n, line) in content.chunks(LINE - 1).enumerate() {
        signs.extend_from_slice(line);
        signs.push(line_check(n, line));
    }
    Ok(in_lines(&signs))
}

fn in_lines(signs: &[u8]) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(signs.len() * 2));
    for (at, sign) in signs.iter().enumerate() {
        if at > 0 && at % GROUP == 0 {
            out.push(if at % LINE == 0 { '\n' } else { ' ' });
        }
        out.push(SIGNS[*sign as usize] as char);
    }
    out
}

/// What was typed, in the lines of the paper, to compare the two.
pub fn as_on_paper(typed: &str) -> Zeroizing<String> {
    let signs = Zeroizing::new(typed.chars().take(MAX_TYPED).filter_map(value_of).collect::<Vec<u8>>());
    in_lines(&signs)
}

/// What a typed sign means. Letters that look like others are taken for those, also the ones of
/// other alphabets, and digits count in the scripts whose keyboards have their own.
fn value_of(typed: char) -> Option<u8> {
    let sign = match typed.to_uppercase().next().unwrap_or(typed) {
        'O' | 'О' | 'Ο' => '0',
        'I' | 'L' | 'І' | 'Ι' | '|' => '1',
        'U' => 'V',
        'А' | 'Α' => 'A',
        'В' | 'Β' => 'B',
        'С' => 'C',
        'Е' | 'Ε' => 'E',
        'Н' | 'Η' => 'H',
        'К' | 'Κ' => 'K',
        'М' | 'Μ' => 'M',
        'Ν' => 'N',
        'Р' | 'Ρ' => 'P',
        'Т' | 'Τ' => 'T',
        'Х' | 'Χ' => 'X',
        'У' | 'Υ' => 'Y',
        'Ζ' => 'Z',
        // Full-width letters of Chinese and Japanese keyboards.
        wide @ 'Ａ'..='Ｚ' => return value_of((wide as u32 - 'Ａ' as u32 + 'A' as u32) as u8 as char),
        other => match ZEROS.iter().find_map(|zero| (other as u32).checked_sub(*zero as u32).filter(|n| *n < 10)) {
            Some(digit) => (b'0' + digit as u8) as char,
            None => other,
        },
    };
    SIGNS.iter().position(|s| *s as char == sign).map(|at| at as u8)
}

/// `n` is the number of the line, from 0.
fn line_is_right(n: usize, line: &[u8]) -> bool {
    line.len() == LINE && line_check(n, &line[..LINE - 1]) == line[LINE - 1]
}

/// The private key in a code without mistakes.
fn open(code: &[u8; ALL]) -> Option<(Zeroizing<String>, IdentityAlgorithm)> {
    if !code.chunks(LINE).enumerate().all(|(n, line)| line_is_right(n, line)) {
        return None;
    }
    let mut bits = Zeroizing::new(Vec::with_capacity(280));
    for line in code.chunks(LINE) {
        line[..LINE - 1].iter().for_each(|sign| bits.extend((0..5).rev().map(|bit| sign >> bit & 1)));
    }
    let number = |bits: &[u8]| bits.iter().fold(0u8, |v, bit| v << 1 | bit);
    let algorithm = number(&bits[..4]);
    let secret = Zeroizing::new(bits[4..260].chunks(8).map(number).collect::<Vec<u8>>());
    let [a, b, c] = checksum(algorithm, &secret);
    if [number(&bits[260..268]), number(&bits[268..276]), number(&bits[276..280]) << 4] != [a, b, c] {
        return None;
    }
    Some((Zeroizing::new(hex::encode(&*secret)), *ALGORITHMS.get(algorithm as usize)?))
}

/// One code can hide only so many mistakes before another code fits as well as the right one: the
/// checksum lets one of a million wrong codes through. The slips looked for stay far below that.
struct Near<'a> {
    keep: &'a mut dyn FnMut(&[u8]),
}

impl Near<'_> {
    /// 60 signs of which some are wrong: any one mistake in up to two lines, or one pair of signs
    /// that look alike in each of them.
    fn wrong(&mut self, typed: &[u8]) {
        let lines: Vec<&[u8]> = typed.chunks(LINE).collect();
        let any = lines.iter().enumerate().filter(|(n, line)| !line_is_right(*n, line)).count() <= 2;
        let mut codes = vec![Zeroizing::new(Vec::with_capacity(ALL))];
        for (n, line) in lines.into_iter().enumerate() {
            let fits = if line_is_right(n, line) { vec![Zeroizing::new(line.to_vec())] } else { line_near(n, line, any) };
            codes = codes
                .iter()
                .flat_map(|start| fits.iter().map(|line| Zeroizing::new([&start[..], &line[..]].concat())))
                .collect();
        }
        codes.iter().for_each(|code| (self.keep)(code));
    }

    /// The right signs in the wrong order: two next to each other, two groups or whole lines.
    fn moved(&mut self, typed: &[u8]) {
        let mut signs = Zeroizing::new(typed.to_vec());
        for at in 1..ALL {
            signs.swap(at - 1, at);
            (self.keep)(&signs);
            signs.swap(at - 1, at);
        }
        for a in 0..ALL / GROUP {
            for b in 0..a {
                let swap = |signs: &mut [u8]| (0..GROUP).for_each(|n| signs.swap(a * GROUP + n, b * GROUP + n));
                swap(&mut signs);
                (self.keep)(&signs);
                swap(&mut signs);
            }
        }
        for order in 0..LINES.pow(LINES as u32) {
            let order: [usize; LINES] = std::array::from_fn(|n| order / LINES.pow(n as u32) % LINES);
            if (0..LINES).all(|line| order.contains(&line)) {
                (self.keep)(&Zeroizing::new(order.iter().flat_map(|n| &typed[n * LINE..][..LINE]).copied().collect::<Vec<u8>>()));
            }
        }
    }

    fn one_missing(&mut self, typed: &[u8]) {
        for at in 0..ALL {
            for sign in 0..32 {
                (self.keep)(&Zeroizing::new([&typed[..at], &[sign], &typed[at..]].concat()));
            }
        }
    }

    /// Something too much: in one place, such as a group typed twice, or around the code, such as the
    /// other words of the printed page.
    fn too_many(&mut self, typed: &[u8]) {
        let extra = typed.len() - ALL;
        for at in 0..=ALL {
            (self.keep)(&Zeroizing::new([&typed[..at], &typed[at + extra..]].concat()));
        }
        typed.windows(ALL).for_each(|code| (self.keep)(code));
    }
}

/// The right lines one mistake away: any sign for any other, or only those that look alike.
fn line_near(n: usize, line: &[u8], any: bool) -> Vec<Zeroizing<Vec<u8>>> {
    let alike = |a: u8, b: u8| {
        let (a, b) = (SIGNS[a as usize], SIGNS[b as usize]);
        ALIKE.contains(&(a, b)) || ALIKE.contains(&(b, a))
    };
    let mut out = Vec::new();
    let mut signs = Zeroizing::new(line.to_vec());
    for at in 0..LINE {
        for sign in (0..32).filter(|sign| any || alike(*sign, line[at])) {
            signs[at] = sign;
            if line_is_right(n, &signs) {
                out.push(signs.clone());
            }
        }
        signs[at] = line[at];
    }
    out
}

/// The accounts whose code is a few common slips away from `typed`.
fn near(typed: &[u8]) -> Vec<(Zeroizing<String>, IdentityAlgorithm)> {
    let mut found: Vec<(Zeroizing<String>, IdentityAlgorithm)> = Vec::new();
    let mut keep = |signs: &[u8]| {
        if let Some(account) = <[u8; ALL]>::try_from(signs).ok().map(Zeroizing::new).and_then(|code| open(&code))
            && !found.contains(&account)
        {
            found.push(account);
        }
    };
    let mut near = Near { keep: &mut keep };
    match typed.len() {
        ALL => {
            near.wrong(typed);
            near.moved(typed);
        }
        n if n + 1 == ALL => near.one_missing(typed),
        n if n > ALL => near.too_many(typed),
        _ => {}
    }
    found
}

/// Numbers of the lines that are not right, as "2" or "2, 3". When something is missing or too much,
/// the lines after it are in their place when counted from the end.
fn wrong_lines(signs: &[u8]) -> String {
    let right = |n: usize| {
        let from_end = signs.len().checked_sub((LINES - n) * LINE);
        [Some(n * LINE), from_end].into_iter().flatten().any(|at| signs.get(at..at + LINE).is_some_and(|line| line_is_right(n, line)))
    };
    let mut wrong: Vec<usize> = (0..LINES).filter(|n| !right(*n)).collect();
    if wrong.is_empty() {
        wrong = (0..LINES).collect();
    }
    wrong.iter().map(|n| (n + 1).to_string()).collect::<Vec<_>>().join(", ")
}

/// The private key (hex) and its algorithm from a code as somebody typed it. Common slips are put
/// right when only one account fits; otherwise the error names the lines to look at.
pub fn read(typed: &str) -> Result<(Zeroizing<String>, IdentityAlgorithm), String> {
    let signs = Zeroizing::new(typed.chars().take(MAX_TYPED).filter_map(value_of).collect::<Vec<u8>>());
    if let Some(found) = <[u8; ALL]>::try_from(&signs[..]).ok().map(Zeroizing::new).and_then(|code| open(&code)) {
        return Ok(found);
    }
    let mut found = near(&signs);
    if found.len() == 1 {
        return Ok(found.remove(0));
    }
    Err(format!("The code is not right yet. Compare line {} with what you wrote down.", wrong_lines(&signs)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(algorithm: IdentityAlgorithm, secret: [u8; 32]) -> (String, String) {
        let identity = crate::keystore_v1::identity_from_secret(algorithm, &secret).unwrap();
        (write(&identity).unwrap().to_string(), hex::encode(secret))
    }

    fn some() -> (String, String) {
        account(IdentityAlgorithm::Secp256k1, std::array::from_fn(|n| (n * 37 + 11) as u8))
    }

    /// Codes are on paper: what they look like can never change.
    #[test]
    fn a_code_stays_the_same_for_ever() {
        for (algorithm, code) in [
            (IdentityAlgorithm::Secp256k1, "02SGA NX9ZH 791RM\nSNGZD 2RZP1 2DJVY\nG2JWN VRM75 F87A1\n6DY8B KRRC6 WZSDN"),
            (IdentityAlgorithm::Ed25519, "22SGA NX9ZH 791RB\nSNGZD 2RZP1 2DJVY\nG2JWN VRM75 F87A1\n6DY8B KRRC6 RENZQ"),
            (IdentityAlgorithm::EcdsaP256, "42SGA NX9ZH 791RF\nSNGZD 2RZP1 2DJVY\nG2JWN VRM75 F87A1\n6DY8B KRRC6 E019S"),
        ] {
            let (written, secret) = account(algorithm, std::array::from_fn(|n| (n * 37 + 11) as u8));
            assert_eq!(written, code);
            let (back, which) = read(&written).unwrap();
            assert_eq!((back.as_str(), which), (secret.as_str(), algorithm));
        }
    }

    #[test]
    fn a_code_is_read_however_it_is_typed() {
        let (code, secret) = some();
        let joined: String = code.split_whitespace().collect();
        for typed in [
            code.to_lowercase(),
            joined.clone(),
            joined.replace('0', "O").replace('1', "l"),
            code.replace(' ', " - ").replace('\n', " / "),
            format!("  {code}\n\n"),
        ] {
            assert_eq!(read(&typed).unwrap().0.as_str(), secret, "{typed}");
        }
    }

    #[test]
    fn one_slip_is_put_right() {
        let (code, secret) = some();
        let signs: Vec<char> = code.chars().filter(|c| !c.is_whitespace()).collect();
        for at in 0..ALL {
            let mut wrong = signs.clone();
            wrong[at] = if wrong[at] == '7' { '8' } else { '7' };
            let mut missing = signs.clone();
            missing.remove(at);
            let mut twice = signs.clone();
            twice.insert(at, twice[at]);
            let mut swapped = signs.clone();
            swapped.swap(at, (at + 1).min(ALL - 1));
            for typed in [wrong, missing, twice, swapped] {
                let typed: String = typed.into_iter().collect();
                assert_eq!(read(&typed).unwrap().0.as_str(), secret, "{typed}");
            }
        }
    }

    #[test]
    fn more_mistakes_are_named_by_their_line() {
        let (code, _) = some();
        let mut lines: Vec<String> = code.lines().map(str::to_string).collect();
        lines[1] = lines[1].chars().rev().collect();
        let error = |lines: &[String]| read(&lines.join("\n")).unwrap_err();
        assert!(error(&lines).contains("line 2 with"), "{}", error(&lines));
        assert_eq!(*as_on_paper(&lines.concat().to_lowercase()), as_on_paper(&lines.join("\n")).to_string());
        assert_eq!(*as_on_paper(&code.replace(['\n', ' '], "")), code);
        lines[3] = "7".into();
        assert!(error(&lines).contains("line 2, 4 with"), "{}", error(&lines));
        assert!(read("").unwrap_err().contains("line 1, 2, 3, 4 with"));
        assert!(read("हिन्दी").is_err());
    }

    fn signs(code: &str) -> Vec<char> {
        code.chars().filter(|c| !c.is_whitespace()).collect()
    }

    /// Many codes with every pair of look-alikes swapped wherever it stands.
    #[test]
    fn signs_that_look_alike_never_open_another_account() {
        let mut slips = 0;
        for n in 0..40u8 {
            let (code, secret) = account(ALGORITHMS[n as usize % 3], Sha256::digest([n]).into());
            let code = signs(&code);
            // One in every line at once.
            let mut all = code.clone();
            for (at, sign) in code.iter().enumerate() {
                for (a, b) in ALIKE.iter().flat_map(|(a, b)| [(a, b), (b, a)]).filter(|(a, _)| **a as char == *sign) {
                    let mut wrong = code.clone();
                    wrong[at] = *b as char;
                    assert_eq!(read(&String::from_iter(&wrong)).unwrap().0.as_str(), secret, "{a} {b}");
                    let line = at / LINE * LINE..(at / LINE + 1) * LINE;
                    if all[line.clone()] == code[line] {
                        all[at] = *b as char;
                    }
                    slips += 1;
                }
            }
            assert_eq!(read(&String::from_iter(&all)).unwrap().0.as_str(), secret);
        }
        assert!(slips > 2000, "{slips}");
    }

    #[test]
    fn groups_and_lines_out_of_order_or_twice_are_put_right() {
        let (code, secret) = some();
        let groups: Vec<&str> = code.split_whitespace().collect();
        let lines: Vec<&str> = code.lines().collect();
        let mut typed = Vec::new();
        for a in 0..groups.len() {
            for b in 0..a {
                let mut swapped = groups.clone();
                swapped.swap(a, b);
                typed.push(swapped.join(" "));
            }
            let mut twice = groups.clone();
            twice.insert(a, groups[a]);
            typed.push(twice.join(" "));
        }
        for a in 0..LINES {
            let mut twice = lines.clone();
            twice.insert(a, lines[a]);
            typed.push(twice.join("\n"));
            typed.push([&lines[a..], &lines[..a]].concat().join("\n"));
        }
        typed.push(format!("{code}BB"));
        typed.push(format!("GhalBol: Recovery code\n{code}\nIf you forget your password, this code opens your account."));
        for typed in typed {
            assert_eq!(read(&typed).unwrap().0.as_str(), secret, "{typed}");
        }
    }

    #[test]
    fn a_missing_group_or_line_is_named_by_its_line() {
        let mut only = 0;
        for n in 0..10u8 {
            let (code, _) = account(IdentityAlgorithm::Secp256k1, Sha256::digest([n]).into());
            for (parts, in_line) in [(code.split_whitespace().collect::<Vec<_>>(), 3), (code.lines().collect(), 1)] {
                for missing in 0..parts.len() {
                    let mut typed = parts.clone();
                    typed.remove(missing);
                    let error = read(&typed.join(" ")).unwrap_err();
                    let line = (missing / in_line + 1).to_string();
                    assert!(error.contains(&line), "{missing}: {error}");
                    only += error.contains(&format!("line {line} with")) as u32;
                }
            }
        }
        // Now and then what is left of the line looks right by chance; then all lines are named.
        assert!(only > 145, "{only}");
    }

    #[test]
    fn other_keyboards_can_type_it() {
        let (code, secret) = some();
        for zero in ZEROS {
            let typed: String = code
                .chars()
                .map(|c| c.to_digit(10).and_then(|n| char::from_u32(zero as u32 + n)).unwrap_or(c))
                .collect();
            assert_eq!(read(&typed).unwrap().0.as_str(), secret, "{typed}");
        }
        let wide = code.chars().map(|c| if c.is_ascii_uppercase() { char::from_u32(c as u32 + 0xFEE0).unwrap() } else { c });
        assert_eq!(read(&wide.collect::<String>()).unwrap().0.as_str(), secret);
        let cyrillic = code.replace('A', "А").replace('B', "в").replace('K', "к").replace('M', "М").replace('X', "х");
        assert_eq!(read(&cyrillic).unwrap().0.as_str(), secret);
    }

    /// Signs typed at random, or many mistakes, must not open some other account.
    #[test]
    fn a_very_wrong_code_opens_nothing() {
        let (code, secret) = some();
        for n in 0..3000u32 {
            let noise = Sha256::digest(n.to_be_bytes());
            let mut typed = signs(&code);
            for (k, byte) in noise.iter().enumerate().take(2 + n as usize % 30) {
                typed[(k * 7 + *byte as usize) % ALL] = SIGNS[noise[(k + 1) % 32] as usize % 32] as char;
            }
            if let Ok(found) = read(&String::from_iter(&typed)) {
                assert_eq!(found.0.as_str(), secret);
            }
        }
    }
}
