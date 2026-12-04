#[cfg(feature = "host")]
pub mod host;
pub mod process;

use std::path::PathBuf;

pub use serde_json;
use serde_json::{Value, json};

pub const TOOLS_VERSION: u32 = 1;
pub const VERSION_SYMBOL: &[u8] = b"sooth_tools_version";
pub const DESCRIBE_SYMBOL: &[u8] = b"sooth_tools_describe";
pub const CALL_SYMBOL: &[u8] = b"sooth_tools_call";
pub const FREE_SYMBOL: &[u8] = b"sooth_tools_free";

#[derive(Clone, Debug, Default)]
pub struct ToolContext {
    pub vault_root: PathBuf,
}

pub trait ToolProvider: Send {
    fn id(&self) -> String;
    fn instructions(&self) -> String {
        String::new()
    }
    fn tools(&self) -> Vec<Value>;
    fn call(&mut self, name: &str, arguments: &Value, context: &ToolContext) -> Result<Value, String>;
    fn work_context(&mut self, _first: &str, _last: &str, _context: &ToolContext) -> Option<Value> {
        None
    }
}

pub fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {"type": "object", "properties": properties, "required": required}
    })
}

pub fn read_only(mut tool: Value) -> Value {
    tool["annotations"] = json!({"readOnlyHint": true});
    tool
}

#[doc(hidden)]
pub mod ffi {
    use std::ffi::{CStr, CString, c_char};
    use std::path::PathBuf;

    use serde_json::{Value, json};

    use crate::{ToolContext, ToolProvider};

    pub fn into_raw(value: Value) -> *mut c_char {
        CString::new(value.to_string()).unwrap_or_default().into_raw()
    }

    pub unsafe fn parse(request: *const c_char) -> Value {
        if request.is_null() {
            return Value::Null;
        }
        let text = unsafe { CStr::from_ptr(request) }.to_string_lossy();
        serde_json::from_str(&text).unwrap_or(Value::Null)
    }

    pub unsafe fn free(value: *mut c_char) {
        if !value.is_null() {
            drop(unsafe { CString::from_raw(value) });
        }
    }

    pub fn panicked() -> Value {
        json!({"error": "the plugin failed while running the tool"})
    }

    pub fn describe(provider: &dyn ToolProvider) -> Value {
        json!({
            "id": provider.id(),
            "instructions": provider.instructions(),
            "tools": provider.tools(),
        })
    }

    pub fn dispatch(provider: &mut dyn ToolProvider, request: &Value) -> Value {
        let text = |key: &str| request.get(key).and_then(Value::as_str).unwrap_or_default();
        let context = ToolContext {
            vault_root: PathBuf::from(text("vault")),
        };
        match text("op") {
            "work_context" => json!({"ok": provider.work_context(text("from"), text("to"), &context)}),
            _ => {
                let arguments = request.get("arguments").cloned().unwrap_or_else(|| json!({}));
                match provider.call(text("name"), &arguments, &context) {
                    Ok(value) => json!({"ok": value}),
                    Err(message) => json!({"error": message}),
                }
            }
        }
    }
}

#[macro_export]
macro_rules! export_tools {
    ($constructor:expr) => {
        static SOOTH_TOOLS: std::sync::Mutex<Option<Box<dyn $crate::ToolProvider>>> = std::sync::Mutex::new(None);

        fn sooth_tools_with<R>(run: impl FnOnce(&mut dyn $crate::ToolProvider) -> R) -> R {
            let mut guard = SOOTH_TOOLS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let provider = guard.get_or_insert_with(|| Box::new($constructor));
            run(provider.as_mut())
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn sooth_tools_version() -> u32 {
            $crate::TOOLS_VERSION
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn sooth_tools_describe() -> *mut std::ffi::c_char {
            let value = std::panic::catch_unwind(|| sooth_tools_with(|provider| $crate::ffi::describe(provider)))
                .unwrap_or_else(|_| $crate::ffi::panicked());
            $crate::ffi::into_raw(value)
        }

        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn sooth_tools_call(request: *const std::ffi::c_char) -> *mut std::ffi::c_char {
            let request = unsafe { $crate::ffi::parse(request) };
            let value = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                sooth_tools_with(|provider| $crate::ffi::dispatch(provider, &request))
            }))
            .unwrap_or_else(|_| $crate::ffi::panicked());
            $crate::ffi::into_raw(value)
        }

        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn sooth_tools_free(value: *mut std::ffi::c_char) {
            unsafe { $crate::ffi::free(value) }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Echo;

    impl ToolProvider for Echo {
        fn id(&self) -> String {
            "echo".into()
        }

        fn tools(&self) -> Vec<Value> {
            vec![read_only(tool("echo_vault", "Echo", json!({}), &[]))]
        }

        fn call(&mut self, name: &str, arguments: &Value, context: &ToolContext) -> Result<Value, String> {
            match name {
                "echo_vault" => Ok(json!({"vault": context.vault_root, "arguments": arguments})),
                _ => Err(format!("unknown tool {name}")),
            }
        }

        fn work_context(&mut self, first: &str, last: &str, _context: &ToolContext) -> Option<Value> {
            Some(json!({ first: last }))
        }
    }

    export_tools!(Echo);

    fn round_trip(request: Value) -> Value {
        let request = std::ffi::CString::new(request.to_string()).unwrap();
        let raw = unsafe { sooth_tools_call(request.as_ptr()) };
        let text = unsafe { std::ffi::CStr::from_ptr(raw) }.to_string_lossy().to_string();
        unsafe { sooth_tools_free(raw) };
        serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn exported_symbols_speak_json() {
        assert_eq!(sooth_tools_version(), TOOLS_VERSION);
        let raw = sooth_tools_describe();
        let described: Value =
            serde_json::from_str(&unsafe { std::ffi::CStr::from_ptr(raw) }.to_string_lossy()).unwrap();
        unsafe { sooth_tools_free(raw) };
        assert_eq!(described["id"], "echo");
        assert_eq!(described["tools"][0]["annotations"]["readOnlyHint"], true);
        let called = round_trip(json!({"name": "echo_vault", "arguments": {"x": 1}, "vault": "/v"}));
        assert_eq!(called["ok"]["vault"], "/v");
        assert_eq!(called["ok"]["arguments"]["x"], 1);
        assert!(
            round_trip(json!({"name": "nope"}))["error"]
                .as_str()
                .unwrap()
                .contains("nope")
        );
        let context = round_trip(json!({"op": "work_context", "from": "2026-11-01", "to": "2026-11-02"}));
        assert_eq!(context["ok"]["2026-11-01"], "2026-11-02");
    }
}
