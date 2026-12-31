//! Integration tests for assistant FFI persistence across engine restarts.

use std::collections::HashMap;
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use daze_ffi::*;

#[derive(Default)]
struct Keychain(Mutex<HashMap<String, Vec<u8>>>);

impl SecretStore for Keychain {
    fn get(&self, key: String) -> Result<Option<Vec<u8>>, SecretError> {
        Ok(self.0.lock().unwrap().get(&key).cloned())
    }

    fn set(&self, key: String, value: Vec<u8>) -> Result<(), SecretError> {
        self.0.lock().unwrap().insert(key, value);
        Ok(())
    }

    fn delete(&self, key: String) -> Result<(), SecretError> {
        self.0.lock().unwrap().remove(&key);
        Ok(())
    }
}

#[test]
fn assistants_are_there_again_after_a_restart() {
    let folder = std::env::temp_dir().join(format!("daze-ffi-mcp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir(&folder).unwrap();
    let keychain = Arc::new(Keychain::default());
    let open = || {
        let config = EngineConfig {
            database_path: folder.join("daze.db").to_str().unwrap().to_string(),
            device_zone: "America/New_York".to_string(),
            sync_server: None,
        };
        DazeEngine::open(config, keychain.clone()).unwrap()
    };
    let daze = open();
    daze.start_assistants().unwrap();
    assert_eq!(daze.assistants().unwrap().status, AssistantStatus::Off);

    // Bind an ephemeral port and release it immediately so the engine can claim it.
    let port = {
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        socket.local_addr().unwrap().port()
    };
    let port_error = daze.set_assistants_port(80);
    assert!(matches!(port_error, Err(DazeError::InvalidInput { .. })));
    daze.set_assistants_port(port).unwrap();
    daze.set_assistants_enabled(true).unwrap();
    let helper = "/Applications/Daze.app/Contents/Helpers/daze-mcp";
    let add = |name: &str| daze.add_assistant(name.into(), AssistantAccess::View, helper.into());
    assert!(matches!(add("  "), Err(DazeError::InvalidInput { .. })));
    let new = add("Claude").unwrap();
    for text in [
        &new.config_file,
        &new.config_entry,
        &new.claude_code_command,
    ] {
        assert!(text.contains(helper) && text.contains(&port.to_string()));
    }
    daze.set_assistant_access(new.id.clone(), AssistantAccess::Edit)
        .unwrap();
    let calendar = daze.calendars().unwrap()[0].id.clone();
    daze.set_calendar_hidden_from_assistants(calendar.clone(), true)
        .unwrap();
    drop(daze);

    let daze = open();
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    daze.start_assistants().unwrap();
    let view = daze.assistants().unwrap();
    assert_eq!((view.is_enabled, view.port), (true, port));
    assert_eq!(view.status, AssistantStatus::On);
    assert!(TcpStream::connect(("127.0.0.1", port)).is_ok());
    assert_eq!(view.hidden_calendar_ids, [calendar]);
    let claude = &view.assistants[0];
    assert_eq!(claude.name, "Claude");
    assert_eq!(claude.access, AssistantAccess::Edit);
    assert_eq!((claude.last_used_ms, claude.is_connected), (None, false));

    daze.remove_assistant(new.id.clone()).unwrap();
    let gone = daze.remove_assistant(new.id);
    assert!(matches!(gone, Err(DazeError::NotFound { .. })));
    let left = keychain.0.lock().unwrap();
    assert!(!left.keys().any(|key| key.contains("assistant")));
    drop(left);
    drop(daze);
    let _ = std::fs::remove_dir_all(&folder);
}
