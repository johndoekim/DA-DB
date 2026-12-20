//! `varchar` 바이트의 문자셋. 열마다 온 정렬 규칙(collation)에서 코드 페이지를 찾는다.

use std::borrow::Cow;

use encoding_rs::Encoding;

/// `varchar` 바이트를 글자로 바꾸는 방법.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Charset {
    /// `encoding_rs`가 아는 코드 페이지.
    Known(&'static Encoding),
    /// MS-DOS 코드 페이지(437, 850). `encoding_rs`에 없어 위쪽 128자의 표를 쓴다.
    Dos(&'static [char; 128]),
}

impl Charset {
    /// 정렬 규칙 5바이트: 앞 4바이트(리틀 엔디언)의 아래 20비트가 LCID, 26번 비트가 UTF-8, 마지막 바이트가 SQL 정렬 번호다.
    /// SQL 정렬 번호가 있으면 그것이 코드 페이지를 정한다.
    pub(crate) fn of(collation: [u8; 5]) -> Self {
        const UTF8: u32 = 1 << 26;
        let [a, b, c, d, sort] = collation;
        let info = u32::from_le_bytes([a, b, c, d]);
        if info & UTF8 != 0 {
            return Self::Known(encoding_rs::UTF_8);
        }
        by_sort_id(sort).unwrap_or_else(|| Self::Known(by_lcid(info & 0xF_FFFF)))
    }

    pub(crate) fn decode(self, bytes: &[u8]) -> Cow<'_, str> {
        match self {
            Self::Known(encoding) => encoding.decode_without_bom_handling(bytes).0,
            Self::Dos(high) => bytes
                .iter()
                .map(|&byte| match byte.checked_sub(0x80) {
                    Some(index) => high[usize::from(index)],
                    None => char::from(byte),
                })
                .collect::<String>()
                .into(),
        }
    }
}

/// SQL 정렬 번호(`SQL_…` 정렬 규칙)의 코드 페이지. 0이면 Windows 정렬 규칙이라 LCID로 찾는다.
fn by_sort_id(sort: u8) -> Option<Charset> {
    Some(Charset::Known(match sort {
        30..=35 => return Some(Charset::Dos(&CP437)),
        40..=45 | 49 | 55..=61 => return Some(Charset::Dos(&CP850)),
        50..=54 | 71..=75 | 183..=186 | 210..=217 => encoding_rs::WINDOWS_1252,
        80..=98 => encoding_rs::WINDOWS_1250,
        104..=108 => encoding_rs::WINDOWS_1251,
        112..=114 | 120..=124 => encoding_rs::WINDOWS_1253,
        128..=130 => encoding_rs::WINDOWS_1254,
        136..=138 => encoding_rs::WINDOWS_1255,
        144..=146 => encoding_rs::WINDOWS_1256,
        152..=160 => encoding_rs::WINDOWS_1257,
        192 | 193 | 200 => encoding_rs::SHIFT_JIS,
        194 | 195 | 201 => encoding_rs::EUC_KR,
        196 | 197 | 202 => encoding_rs::BIG5,
        198 | 199 | 203 => encoding_rs::GBK,
        204..=206 => encoding_rs::WINDOWS_874,
        _ => return None,
    }))
}

/// Windows 정렬 규칙의 LCID가 쓰는 코드 페이지. 아래 10비트가 언어이고, 그 위가 지역이다. 모르는 언어는 서유럽(1252)이다.
fn by_lcid(lcid: u32) -> &'static Encoding {
    let language = lcid & 0x3FF;
    let region = (lcid >> 10) & 0x3F;
    match language {
        // 지역이 글자를 정하는 언어. 중국어: 중국(2)과 싱가포르(4)는 간체, 나머지는 번체.
        0x04 if matches!(region, 2 | 4) => encoding_rs::GBK,
        0x04 => encoding_rs::BIG5,
        // 크로아티아어·세르비아어·보스니아어: 키릴을 쓰는 지역.
        0x1A if matches!(region, 3 | 7 | 8 | 10 | 12) => encoding_rs::WINDOWS_1251,
        // 아제르바이잔어와 우즈베크어: 키릴(2).
        0x2C | 0x43 if region == 2 => encoding_rs::WINDOWS_1251,
        0x11 => encoding_rs::SHIFT_JIS,
        0x12 => encoding_rs::EUC_KR,
        0x1E => encoding_rs::WINDOWS_874,
        0x0D => encoding_rs::WINDOWS_1255,
        // 아랍어, 우르두어, 페르시아어, 위구르어, 다리어.
        0x01 | 0x20 | 0x29 | 0x80 | 0x8C => encoding_rs::WINDOWS_1256,
        0x08 => encoding_rs::WINDOWS_1253,
        // 튀르키예어, 라틴 글자의 아제르바이잔어와 우즈베크어.
        0x1F | 0x2C | 0x43 => encoding_rs::WINDOWS_1254,
        // 에스토니아어, 라트비아어, 리투아니아어.
        0x25..=0x27 => encoding_rs::WINDOWS_1257,
        // 체코어, 헝가리어, 폴란드어, 루마니아어, 크로아티아어 등, 슬로바키아어, 알바니아어, 슬로베니아어, 투르크멘어.
        0x05 | 0x0E | 0x15 | 0x18 | 0x1A | 0x1B | 0x1C | 0x24 | 0x42 => encoding_rs::WINDOWS_1250,
        // 불가리아어, 러시아어, 우크라이나어, 벨라루스어, 마케도니아어, 카자흐어, 키르기스어, 타타르어, 몽골어, 바시키르어,
        // 야쿠트어, 타지크어.
        0x02 | 0x19 | 0x22 | 0x23 | 0x2F | 0x3F | 0x40 | 0x44 | 0x50 | 0x6D | 0x85 | 0x28 => {
            encoding_rs::WINDOWS_1251
        }
        // 베트남어.
        0x2A => encoding_rs::WINDOWS_1258,
        _ => encoding_rs::WINDOWS_1252,
    }
}

const fn table(text: &str) -> [char; 128] {
    let bytes = text.as_bytes();
    let mut out = ['\0'; 128];
    let mut at = 0;
    let mut index = 0;
    while index < 128 {
        let first = bytes[at] as u32;
        let (code, len) = if first < 0x80 {
            (first, 1)
        } else if first < 0xE0 {
            (((first & 0x1F) << 6) | (bytes[at + 1] as u32 & 0x3F), 2)
        } else {
            (
                ((first & 0x0F) << 12)
                    | ((bytes[at + 1] as u32 & 0x3F) << 6)
                    | (bytes[at + 2] as u32 & 0x3F),
                3,
            )
        };
        out[index] = match char::from_u32(code) {
            Some(ch) => ch,
            None => panic!("표의 글자는 모두 유효하다"),
        };
        at += len;
        index += 1;
    }
    assert!(at == bytes.len(), "표는 128자다");
    out
}

/// 코드 페이지 437의 0x80~0xFF.
static CP437: [char; 128] = table(concat!(
    "ÇüéâäàåçêëèïîìÄÅ",
    "ÉæÆôöòûùÿÖÜ¢£¥₧ƒ",
    "áíóúñÑªº¿⌐¬½¼¡«»",
    "░▒▓│┤╡╢╖╕╣║╗╝╜╛┐",
    "└┴┬├─┼╞╟╚╔╩╦╠═╬╧",
    "╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀",
    "αßΓπΣσµτΦΘΩδ∞φε∩",
    "≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}",
));

/// 코드 페이지 850의 0x80~0xFF.
static CP850: [char; 128] = table(concat!(
    "ÇüéâäàåçêëèïîìÄÅ",
    "ÉæÆôöòûùÿÖÜø£Ø×ƒ",
    "áíóúñÑªº¿®¬½¼¡«»",
    "░▒▓│┤ÁÂÀ©╣║╗╝¢¥┐",
    "└┴┬├─┼ãÃ╚╔╩╦╠═╬¤",
    "ðÐÊËÈıÍÎÏ┘┌█▄¦Ì▀",
    "ÓßÔÒõÕµþÞÚÛÙýÝ¯´",
    "\u{ad}±‗¾¶§÷¸°¨·¹³²■\u{a0}",
));
