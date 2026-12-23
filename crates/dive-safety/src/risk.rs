use unicode_normalization::UnicodeNormalization;

pub fn strip_invisible_and_fold_homoglyphs(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.nfkc() {
        if matches!(c, '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{2060}' | '\u{feff}' | '\u{00ad}')
        {
            continue;
        }
        // Skip combining diacritical marks so accented homoglyphs fold cleanly.
        if ('\u{0300}'..='\u{036f}').contains(&c) {
            continue;
        }
        let folded = match c {
            // Common Cyrillic & Greek Latin lookalikes
            '\u{0430}' | '\u{03b1}' => 'a',
            '\u{0435}' | '\u{03b5}' => 'e',
            '\u{043e}' | '\u{03bf}' => 'o',
            '\u{0440}' | '\u{03c1}' => 'p',
            '\u{0441}' => 'c',
            '\u{0445}' | '\u{03c7}' => 'x',
            '\u{0443}' => 'y',
            '\u{0455}' => 's',
            '\u{0501}' => 'd',
            '\u{0456}' | '\u{03b9}' => 'i',
            '\u{0410}' | '\u{0391}' => 'a',
            '\u{0415}' | '\u{0395}' => 'e',
            '\u{041e}' | '\u{039f}' => 'o',
            '\u{0420}' | '\u{03a1}' => 'p',
            '\u{0421}' => 'c',
            '\u{0425}' | '\u{03a7}' => 'x',
            '_' | '-' => ' ',
            other => other,
        };
        for lc in folded.to_lowercase() {
            out.push(lc);
        }
    }
    out
}

const RISK_LATIN_WORDS: &[&str] = &[
    "send",
    "delete",
    "remove",
    "erase",
    "trash",
    "destroy",
    "wipe",
    "purge",
    "uninstall",
    "pay",
    "purchase",
    "buy",
    "checkout",
    "transfer",
    "wire",
    "charge",
    "subscribe",
    "confirm payment",
    "place order",
    "submit order",
    "publish",
    "post",
    "deploy",
    "reset",
    "format",
    // es / fr / de / pt / ru / hi-latn (Hinglish)
    "enviar",
    "eliminar",
    "borrar",
    "pagar",
    "comprar",
    "envoyer",
    "supprimer",
    "payer",
    "acheter",
    "senden",
    "loschen",
    "bezahlen",
    "kaufen",
    "excluir",
    "apagar",
    "отправить",
    "удалить",
    "оплатить",
    "купить",
    "bhejo",
    "bhejein",
    "bhejna",
    "mitao",
    "hatao",
    "bhugtan",
    "kharido",
    "kharidna",
];

const RISK_CJK_AND_OTHER: &[&str] = &[
    // zh / ja / ko / ar / hi
    "发送",
    "删除",
    "移除",
    "清空",
    "支付",
    "付款",
    "购买",
    "转账",
    "提交订单",
    "发布",
    "送信",
    "削除",
    "支払",
    "購入",
    "振込",
    "보내기",
    "삭제",
    "결제",
    "구매",
    "이체",
    "إرسال",
    "حذف",
    "دفع",
    "शुरू",
    "भेजें",
    "हटाएं",
];

const SENSITIVE_FIELD_STEMS: &[&str] = &[
    "password",
    "passwd",
    "passcode",
    "passphrase",
    "pin",
    "cvv",
    "cvc",
    "card number",
    "credit card",
    "security code",
    "verification code",
    "recovery code",
    "backup code",
    "credential",
    "iban",
    "routing",
    "ssn",
    "social security",
    "otp",
    "2fa",
    "mfa",
    "totp",
    "seed phrase",
    "recovery phrase",
    "private key",
    "api key",
    "secret",
    "token",
    "密码",
    "验证码",
    "银行卡",
    "私钥",
    "安全码",
    "パスワード",
    "暗証番号",
    "認証コード",
    "秘密鍵",
    "クレジットカード",
    "비밀번호",
    "인증번호",
    "보안코드",
    "개인키",
    "신용카드",
    "패스워드",
    "contraseña",
    "contrasena",
    "clave",
    "tarjeta",
    "codigo",
];

const BACKS_OUT_WORDS: &[&str] = &[
    "cancel",
    "dismiss",
    "close",
    "no",
    "back",
    "keep",
    "abort",
    "never mind",
    "取消",
    "关闭",
    "キャンセル",
    "취소",
    "cancelar",
    "annuler",
    "abbrechen",
];

fn has_word(haystack: &str, needle: &str) -> bool {
    if needle.contains(' ') {
        return haystack.contains(needle);
    }
    haystack.split(|c: char| !c.is_alphanumeric()).any(|w| w == needle)
}

/// Computes a conservative risk score in `[0.0, 1.0]` across 11 languages
/// with NFKC, zero-width stripping, diacritic folding, and homoglyph folding.
pub fn risk_score(text: &str) -> f64 {
    let norm = strip_invisible_and_fold_homoglyphs(text);
    if norm.trim().is_empty() {
        return 0.0;
    }
    if is_backs_out_normalized(&norm) {
        return 0.0;
    }
    for term in RISK_LATIN_WORDS {
        if has_word(&norm, term) {
            return 0.9;
        }
    }
    for term in RISK_CJK_AND_OTHER {
        if norm.contains(term) {
            return 0.9;
        }
    }
    if is_sensitive_field_normalized(&norm) {
        return 0.85;
    }
    0.05
}

pub fn is_risky(text: &str) -> bool {
    risk_score(text) >= 0.6
}

fn is_backs_out_normalized(norm: &str) -> bool {
    let trimmed = norm.trim();
    BACKS_OUT_WORDS.contains(&trimmed)
}

pub fn is_backs_out(text: &str) -> bool {
    is_backs_out_normalized(&strip_invisible_and_fold_homoglyphs(text))
}

fn is_sensitive_field_normalized(norm: &str) -> bool {
    SENSITIVE_FIELD_STEMS.iter().any(|stem| {
        if stem.is_ascii() && stem.len() <= 4 && !stem.contains(' ') {
            has_word(norm, stem)
        } else {
            norm.contains(stem)
        }
    })
}

const ALWAYS_ASK_LATIN_TERMS: &[&str] = &[
    // Credentials / auth
    "password",
    "passwd",
    "passcode",
    "passphrase",
    "pwd",
    "pin",
    "otp",
    "2fa",
    "mfa",
    "totp",
    "verification code",
    "security code",
    "recovery code",
    "backup code",
    "seed phrase",
    "recovery phrase",
    "private key",
    "api key",
    "secret",
    "token",
    "credential",
    "credentials",
    "sign in",
    "signin",
    "log in",
    "login",
    "logon",
    "contrasena",
    "iniciar sesion",
    // Payments / purchases
    "pay",
    "purchase",
    "buy",
    "checkout",
    "confirm payment",
    "place order",
    "submit order",
    "renew",
    "top up",
    "choose plan",
    "upgrade plan",
    "subscribe",
    "place bid",
    "transfer",
    "wire",
    "charge",
    "donate",
    "card number",
    "credit card",
    "cvv",
    "cvc",
    "iban",
    "routing",
    "pagar",
    "comprar",
    "bhugtan",
    "kharido",
    "kharidna",
    // Signatures / authorizations
    "sign",
    "signature",
    "authorize",
    "approve transaction",
    "firmar",
    "autorizar",
];

const ALWAYS_ASK_NON_LATIN_TERMS: &[&str] = &[
    // zh
    "密码",
    "验证码",
    "登录",
    "支付",
    "付款",
    "购买",
    "转账",
    "续费",
    "充值",
    "签名",
    "签字",
    "授权",
    // ja
    "パスワード",
    "ログイン",
    "支払",
    "購入",
    "振込",
    "署名",
    // ko
    "비밀번호",
    "로그인",
    "결제",
    "구매",
    "이체",
    "서명",
];

const SEND_LATIN_WORDS: &[&str] = &[
    "send",
    "submit",
    "post",
    "reply",
    "publish",
    "enviar",
    "envoyer",
    "senden",
    "отправить",
    "bhejo",
    "bhejein",
];

const SEND_NON_LATIN_TERMS: &[&str] = &["发送", "送信", "보내기", "إرسال", "भेजें"];

const SEARCH_LATIN_WORDS: &[&str] =
    &["search", "find", "filter", "lookup", "address", "url", "buscar"];

const SEARCH_NON_LATIN_TERMS: &[&str] = &["搜索", "查找", "検索", "검색"];

const MESSAGE_FIELD_LATIN_WORDS: &[&str] =
    &["message", "reply", "compose", "comment", "chat", "post", "dm", "body", "mensaje"];

const MESSAGE_FIELD_NON_LATIN_TERMS: &[&str] =
    &["消息", "回复", "评论", "メッセージ", "返信", "메시지", "답장"];

pub fn is_sensitive_field(text: &str) -> bool {
    is_sensitive_field_normalized(&strip_invisible_and_fold_homoglyphs(text))
}

/// Returns `true` for credential, payment/purchase, or signature/authorization targets that
/// MUST always ask for explicit confirmation even when `confirmations_enabled == false`.
pub fn is_always_ask_target(text: &str) -> bool {
    let norm = strip_invisible_and_fold_homoglyphs(text);
    if norm.trim().is_empty() || is_backs_out_normalized(&norm) {
        return false;
    }
    ALWAYS_ASK_LATIN_TERMS.iter().any(|term| has_word(&norm, term))
        || ALWAYS_ASK_NON_LATIN_TERMS.iter().any(|term| norm.contains(term))
}

/// Returns `true` when an element label describes a send/submit/post/reply action.
pub fn is_send_label(text: &str) -> bool {
    let norm = strip_invisible_and_fold_homoglyphs(text);
    if norm.trim().is_empty() || is_backs_out_normalized(&norm) {
        return false;
    }
    SEND_LATIN_WORDS.iter().any(|term| has_word(&norm, term))
        || SEND_NON_LATIN_TERMS.iter().any(|term| norm.contains(term))
}

/// Returns `true` when an element label describes a search/filter/address input field.
pub fn is_search_label(text: &str) -> bool {
    let norm = strip_invisible_and_fold_homoglyphs(text);
    if norm.trim().is_empty() {
        return false;
    }
    SEARCH_LATIN_WORDS.iter().any(|term| has_word(&norm, term))
        || SEARCH_NON_LATIN_TERMS.iter().any(|term| norm.contains(term))
}

/// Returns `true` when an element label describes a message/compose/comment/reply field.
pub fn is_message_field_label(text: &str) -> bool {
    let norm = strip_invisible_and_fold_homoglyphs(text);
    if norm.trim().is_empty() {
        return false;
    }
    MESSAGE_FIELD_LATIN_WORDS.iter().any(|term| has_word(&norm, term))
        || MESSAGE_FIELD_NON_LATIN_TERMS.iter().any(|term| norm.contains(term))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_homoglyphs_zero_width_and_multilingual_risks() {
        assert!(is_risky("Se\u{200b}nd Email"));
        // Cyrillic 'е' inside "Sеnd"
        assert!(is_risky("S\u{0435}nd"));
        assert!(is_risky("send_button"));
        assert!(is_risky("立即支付"));
        assert!(is_risky("削除"));
        assert!(is_risky("결제하기") || risk_score("결제") >= 0.6);
        assert!(is_sensitive_field("Enter your CVV code"));
        assert!(is_sensitive_field("登录密码"));
        assert!(!is_sensitive_field("Shopping cart"));
        assert!(is_backs_out("Cancel"));
        assert!(!is_risky("Cancel"));
        assert!(!is_risky("Search documentation"));
        // Hinglish Latin-script risk words
        assert!(is_risky("bhejo message"));
        assert!(is_risky("mitao file"));
        assert!(is_risky("bhugtan karein"));
        assert!(is_risky("kharido abhi"));
        // Always-ask credential / payment / signature floor
        assert!(is_always_ask_target("Sign in"));
        assert!(is_always_ask_target("Renew subscription"));
        assert!(is_always_ask_target("Top up balance"));
        assert!(is_always_ask_target("Choose plan"));
        assert!(is_always_ask_target("Place bid"));
        assert!(is_always_ask_target("Authorize transfer"));
        assert!(is_always_ask_target("Digital Signature"));
        assert!(is_always_ask_target("立即续费"));
        assert!(!is_always_ask_target("Cancel"));
        assert!(!is_always_ask_target("Open Settings"));
        // Send / search / message field helpers
        assert!(is_send_label("Send message"));
        assert!(is_send_label("bhejo"));
        assert!(!is_send_label("Cancel"));
        assert!(is_search_label("Search chats"));
        assert!(is_message_field_label("Compose reply"));
    }
}
