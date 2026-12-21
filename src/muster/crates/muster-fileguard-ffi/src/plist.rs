//! The policy file a configuration profile names (ADR 0023): the stored
//! rule set, written as a property list instead of JSON, so that
//! `plutil`, `defaults` and an MDM server's file tools read it. Values map
//! one to one: a dictionary is an object, an array an array, a string a
//! string, an integer or a real a number, a Boolean a Boolean. JSON's null
//! has no property list value and leaves its key out; a date or data has
//! no place in a rule set and is refused.
//!
//! Core Foundation reads and writes the files, in any of its formats
//! (XML, binary, OpenStep); this build writes XML.

use serde_json::Value;

/// The deepest nesting accepted; a rule set uses four levels.
#[cfg(target_os = "macos")]
const MAX_DEPTH: usize = 16;

/// The value a property list holds.
#[cfg(target_os = "macos")]
pub fn decode(bytes: &[u8]) -> Result<Value, String> {
    use core_foundation::data::CFData;
    use core_foundation::propertylist::{
        CFPropertyList, CFPropertyListRef, create_with_data, kCFPropertyListImmutable,
    };

    let (list, _format) = create_with_data(CFData::from_buffer(bytes), kCFPropertyListImmutable)
        .map_err(|e| format!("不是属性列表：{}", e.description()))?;
    // SAFETY: a property list Core Foundation just created; its one
    // reference is ours.
    let list = unsafe { CFPropertyList::wrap_under_create_rule(list as CFPropertyListRef) };
    from_cf(&list.as_CFType(), 0)
}

#[cfg(target_os = "macos")]
fn from_cf(value: &core_foundation::base::CFType, depth: usize) -> Result<Value, String> {
    use core_foundation::array::CFArray;
    use core_foundation::base::{CFType, TCFType as _};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::number::CFNumber;
    use core_foundation::string::CFString;
    use core_foundation_sys::number::CFNumberIsFloatType;

    if depth > MAX_DEPTH {
        return Err("属性列表嵌套过深".into());
    }
    if let Some(text) = value.downcast::<CFString>() {
        return Ok(Value::String(text.to_string()));
    }
    if let Some(flag) = value.downcast::<CFBoolean>() {
        return Ok(Value::Bool(flag.into()));
    }
    if let Some(number) = value.downcast::<CFNumber>() {
        // SAFETY: a live CFNumber.
        let float = unsafe { CFNumberIsFloatType(number.as_concrete_TypeRef()) } != 0;
        let number = if float {
            number.to_f64().and_then(serde_json::Number::from_f64)
        } else {
            number.to_i64().map(serde_json::Number::from)
        };
        return number
            .map(Value::Number)
            .ok_or_else(|| "属性列表中的数值超出范围".into());
    }
    if let Some(array) = value.downcast::<CFArray>() {
        return array
            .get_all_values()
            .into_iter()
            .map(|item| {
                // SAFETY: an element of a live array, retained for the call.
                let item = unsafe { CFType::wrap_under_get_rule(item) };
                from_cf(&item, depth + 1)
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array);
    }
    if let Some(dictionary) = value.downcast::<CFDictionary>() {
        let (keys, values) = dictionary.get_keys_and_values();
        let mut object = serde_json::Map::new();
        for (key, item) in keys.into_iter().zip(values) {
            // SAFETY: a key and its value of a live dictionary, retained
            // for the call.
            let key = unsafe { CFType::wrap_under_get_rule(key) };
            let Some(key) = key.downcast::<CFString>() else {
                return Err("属性列表的字典键必须是字符串".into());
            };
            // SAFETY: as above.
            let item = unsafe { CFType::wrap_under_get_rule(item) };
            object.insert(key.to_string(), from_cf(&item, depth + 1)?);
        }
        return Ok(Value::Object(object));
    }
    Err("属性列表含有规则格式不支持的值（日期或数据）".into())
}

/// `value` as an XML property list.
#[cfg(target_os = "macos")]
pub fn encode(value: &Value) -> Result<Vec<u8>, String> {
    use core_foundation::base::TCFType as _;
    use core_foundation::propertylist::{create_data, kCFPropertyListXMLFormat_v1_0};

    let list = to_cf(value, 0)?;
    let data = create_data(list.as_CFTypeRef(), kCFPropertyListXMLFormat_v1_0)
        .map_err(|e| format!("无法写成属性列表：{}", e.description()))?;
    Ok(data.bytes().to_vec())
}

#[cfg(target_os = "macos")]
fn to_cf(value: &Value, depth: usize) -> Result<core_foundation::base::CFType, String> {
    use core_foundation::array::CFArray;
    use core_foundation::base::TCFType as _;
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::number::CFNumber;
    use core_foundation::string::CFString;

    if depth > MAX_DEPTH {
        return Err("规则嵌套过深".into());
    }
    Ok(match value {
        Value::Null => return Err("属性列表不能保存空值".into()),
        Value::Bool(true) => CFBoolean::true_value().as_CFType(),
        Value::Bool(false) => CFBoolean::false_value().as_CFType(),
        Value::Number(number) => match (number.as_i64(), number.as_f64()) {
            (Some(integer), _) => CFNumber::from(integer).as_CFType(),
            (None, Some(_)) if number.is_u64() => {
                return Err(format!("数值 {number} 超出属性列表的整数范围"));
            }
            (None, Some(real)) => CFNumber::from(real).as_CFType(),
            (None, None) => return Err(format!("无法保存数值 {number}")),
        },
        Value::String(text) => CFString::new(text).as_CFType(),
        Value::Array(items) => {
            let items = items
                .iter()
                .map(|item| to_cf(item, depth + 1))
                .collect::<Result<Vec<_>, _>>()?;
            CFArray::from_CFTypes(&items).as_CFType()
        }
        Value::Object(object) => {
            let mut pairs = Vec::with_capacity(object.len());
            for (key, item) in object {
                if item.is_null() {
                    continue;
                }
                pairs.push((CFString::new(key), to_cf(item, depth + 1)?));
            }
            CFDictionary::from_CFType_pairs(&pairs).as_CFType()
        }
    })
}

/// Property lists need Core Foundation: only the macOS extension reads
/// and writes them.
#[cfg(not(target_os = "macos"))]
pub fn decode(_bytes: &[u8]) -> Result<Value, String> {
    Err("只有 macOS 能读取属性列表".into())
}

#[cfg(not(target_os = "macos"))]
pub fn encode(_value: &Value) -> Result<Vec<u8>, String> {
    Err("只有 macOS 能写入属性列表".into())
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_rule_set_round_trips_through_xml() {
        let value = json!({
            "format": "muster.fileguard.rules",
            "version": 2,
            "revision": 9_007_199_254_740_993_u64,
            "rules": [{
                "id": "codex",
                "policy": "Codex · 研发",
                "path": "/Users/example/.codex",
                "operations": ["read", "write"],
                "allow_platform_binaries": true,
                "disabled": false,
                "note": "<&>\"'",
            }],
            "empty": [],
            "nothing": {},
            "ratio": 0.5,
            "negative": -3,
        });
        let bytes = encode(&value).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.starts_with("<?xml"), "{text}");
        assert!(
            text.contains("<key>allow_platform_binaries</key>"),
            "{text}"
        );
        assert!(text.contains("<true/>"), "{text}");
        assert!(
            text.contains("<integer>9007199254740993</integer>"),
            "{text}"
        );
        assert_eq!(decode(&bytes).unwrap(), value);
    }

    #[test]
    fn null_leaves_its_key_out_and_unsupported_values_are_refused() {
        let bytes = encode(&json!({"kept": 1, "gone": null})).unwrap();
        assert_eq!(decode(&bytes).unwrap(), json!({"kept": 1}));
        assert!(encode(&json!([null])).is_err());
        assert!(encode(&json!({"big": u64::MAX})).is_err());

        let date = br#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>when</key><date>2026-12-21T00:00:00Z</date></dict></plist>"#;
        assert!(decode(date).unwrap_err().contains("日期或数据"));
        assert!(decode(b"{not a plist").is_err());
        assert!(decode(b"").is_err());
    }

    #[test]
    fn a_binary_property_list_is_read_too() {
        use core_foundation::base::TCFType as _;
        use core_foundation::boolean::CFBoolean;
        use core_foundation::dictionary::CFDictionary;
        use core_foundation::propertylist::{create_data, kCFPropertyListBinaryFormat_v1_0};
        use core_foundation::string::CFString;

        let dictionary = CFDictionary::from_CFType_pairs(&[(
            CFString::new("on"),
            CFBoolean::true_value().as_CFType(),
        )]);
        let data =
            create_data(dictionary.as_CFTypeRef(), kCFPropertyListBinaryFormat_v1_0).unwrap();
        assert!(data.bytes().starts_with(b"bplist"));
        assert_eq!(decode(data.bytes()).unwrap(), json!({"on": true}));
    }
}
