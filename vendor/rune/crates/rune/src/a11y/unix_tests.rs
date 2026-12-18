//! Regression tests for Linux AT-SPI `TableCell` column/row header resolution and vendored
//! `accesskit_atspi_common` / `accesskit_unix` patch parity (`#5071`).

use accesskit::Role;

use super::tests_support::ak_node;
use crate::{Cx, El, Env, Runtime, col, row, text};

const ATSPI_NODE_RS: &str =
    include_str!("../../../../vendor/accesskit_atspi_common/src/node.rs");
const ATSPI_COMMON_PATCH: &str =
    include_str!("../../../../vendor/accesskit_atspi_common.patch");
const UNIX_TABLE_CELL_RS: &str =
    include_str!("../../../../vendor/accesskit_unix/src/atspi/interfaces/table_cell.rs");
const UNIX_PATCH: &str = include_str!("../../../../vendor/accesskit_unix.patch");

#[test]
fn table_headers_and_spans_emit_accesskit_roles_and_zero_based_indices() {
    fn view(_: &(), _: &mut Cx<()>) -> El {
        col().size(480.0, 240.0).child(
            col().key("tbl").role("table").label("Sales").row_count(3).column_count(3)
                .child(
                    row().key("hdr_row").role("row").row_index(1)
                        .child(text("Region").key("h_region").role("columnheader").row_index(1).column_index(1))
                        .child(text("Q1-Q2").key("h_half").role("columnheader").row_index(1).column_index(2).column_span(2)),
                )
                .child(
                    row().key("row_east").role("row").row_index(2)
                        .child(text("East").key("rh_east").role("rowheader").row_index(2).column_index(1).row_span(2))
                        .child(text("120").key("c_e1").role("cell").row_index(2).column_index(2))
                        .child(text("140").key("c_e2").role("cell").row_index(2).column_index(3)),
                )
                .child(
                    row().key("row_east_sub").role("row").row_index(3)
                        .child(text("260").key("c_etotal").role("cell").row_index(3).column_index(2).column_span(2)),
                ),
        )
    }

    let mut rt = Runtime::new((), view, (480.0, 240.0), Env::new(true, 1.0));
    rt.frame(0.0);
    let tree = rt.accessibility_tree();

    let (_, tbl) = ak_node(&tree, "tbl");
    assert_eq!(tbl.role(), Role::Table);

    let (_, h_half) = ak_node(&tree, "h_half");
    assert_eq!(h_half.role(), Role::ColumnHeader);
    assert_eq!((h_half.row_index(), h_half.column_index()), (Some(0), Some(1)));
    assert_eq!(h_half.column_span(), Some(2));

    let (_, rh_east) = ak_node(&tree, "rh_east");
    assert_eq!(rh_east.role(), Role::RowHeader);
    assert_eq!((rh_east.row_index(), rh_east.column_index()), (Some(1), Some(0)));
    assert_eq!(rh_east.row_span(), Some(2));

    let (_, c_etotal) = ak_node(&tree, "c_etotal");
    assert_eq!(c_etotal.role(), Role::Cell);
    assert_eq!((c_etotal.row_index(), c_etotal.column_index()), (Some(2), Some(1)));
    assert_eq!(c_etotal.column_span(), Some(2));
}

#[test]
fn atspi_table_cell_header_vendor_matches_patches() {
    assert!(ATSPI_NODE_RS.contains("pub fn table_cell_column_header_cells(&self) -> Result<Vec<FullNodeId>>"));
    assert!(ATSPI_NODE_RS.contains("pub fn table_cell_row_header_cells(&self) -> Result<Vec<FullNodeId>>"));
    assert!(ATSPI_NODE_RS.contains("fn table_cell_headers("));
    assert!(ATSPI_NODE_RS.contains("Role::ColumnHeader"));
    assert!(ATSPI_NODE_RS.contains("Role::RowHeader"));
    assert!(ATSPI_NODE_RS.contains("if is_table_role(role)"));
    assert!(ATSPI_NODE_RS.contains("cell.id == target_id"));

    assert!(ATSPI_COMMON_PATCH.contains("+    pub fn table_cell_column_header_cells(&self) -> Result<Vec<FullNodeId>>"));
    assert!(ATSPI_COMMON_PATCH.contains("+    pub fn table_cell_row_header_cells(&self) -> Result<Vec<FullNodeId>>"));
    assert!(ATSPI_COMMON_PATCH.contains("+fn table_cell_headers("));

    assert!(UNIX_TABLE_CELL_RS.contains("fn get_column_header_cells(&self) -> fdo::Result<Vec<OwnedObjectAddress>>"));
    assert!(UNIX_TABLE_CELL_RS.contains("fn get_row_header_cells(&self) -> fdo::Result<Vec<OwnedObjectAddress>>"));
    assert!(UNIX_TABLE_CELL_RS.contains(".table_cell_column_header_cells()"));
    assert!(UNIX_TABLE_CELL_RS.contains(".table_cell_row_header_cells()"));
    assert!(!UNIX_TABLE_CELL_RS.contains("Header cells aren't linked"));

    assert!(UNIX_PATCH.contains("+    fn get_column_header_cells(&self) -> fdo::Result<Vec<OwnedObjectAddress>>"));
    assert!(UNIX_PATCH.contains("+    fn get_row_header_cells(&self) -> fdo::Result<Vec<OwnedObjectAddress>>"));
    assert!(UNIX_PATCH.contains("+            .table_cell_column_header_cells()"));
    assert!(UNIX_PATCH.contains("+            .table_cell_row_header_cells()"));
    assert!(!UNIX_PATCH.contains("Header cells aren't linked"));
}

#[cfg(all(feature = "accessibility", target_os = "linux", feature = "dbus"))]
#[test]
fn decodes_atspi_screen_reader_enabled_values_and_properties_changed() {
    use std::collections::HashMap;
    use zbus::zvariant::{OwnedValue, Value};

    use super::unix::status::{
        decode_bool_value, decode_properties_changed, decode_screen_reader_reply,
    };

    assert_eq!(decode_bool_value(&Value::Bool(true)), Some(true));
    assert_eq!(decode_bool_value(&Value::Bool(false)), Some(false));
    assert_eq!(decode_bool_value(&Value::Value(Box::new(Value::Bool(true)))), Some(true));
    assert_eq!(
        decode_bool_value(&Value::Value(Box::new(Value::Value(Box::new(Value::Bool(false)))))),
        Some(false),
    );
    assert_eq!(decode_bool_value(&Value::U32(1)), None);
    assert_eq!(decode_bool_value(&Value::Str("true".into())), None);

    assert!(decode_screen_reader_reply(&Value::Bool(true)));
    assert!(decode_screen_reader_reply(&Value::Value(Box::new(Value::Bool(true)))));
    assert!(!decode_screen_reader_reply(&Value::Bool(false)));
    assert!(!decode_screen_reader_reply(&Value::U32(1)));

    let enabled_map = HashMap::from([("ScreenReaderEnabled".to_owned(), OwnedValue::from(true))]);
    assert_eq!(decode_properties_changed("org.a11y.Status", &enabled_map), Some(true));
    assert_eq!(decode_properties_changed("org.other.Status", &enabled_map), None);

    let wrapped = OwnedValue::try_from(Value::Value(Box::new(Value::Bool(true)))).unwrap();
    let wrapped_map = HashMap::from([("ScreenReaderEnabled".to_owned(), wrapped)]);
    assert_eq!(decode_properties_changed("org.a11y.Status", &wrapped_map), Some(true));

    let disabled_map = HashMap::from([("ScreenReaderEnabled".to_owned(), OwnedValue::from(false))]);
    assert_eq!(decode_properties_changed("org.a11y.Status", &disabled_map), Some(false));

    let missing_map = HashMap::from([("IsEnabled".to_owned(), OwnedValue::from(true))]);
    assert!(!decode_properties_changed("org.a11y.Status", &missing_map).unwrap_or(false));

    let empty_map: HashMap<String, OwnedValue> = HashMap::new();
    assert!(!decode_properties_changed("org.a11y.Status", &empty_map).unwrap_or(false));
}

#[cfg(all(feature = "accessibility", target_os = "linux", feature = "dbus"))]
#[test]
fn atspi_watcher_invalidation_errors_and_stream_end_clear_stale_state_with_bounded_backoff() {
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;
    use zbus::zvariant::Value;

    use super::unix::status::{
        INITIAL_BACKOFF, MAX_BACKOFF, ReadError, reconnect_backoff, resolve_invalidation_read,
        update_cached_flag,
    };

    // Bounded exponential backoff: 1 s -> 2 s -> 4 s -> 8 s -> 16 s -> 30 s cap (no overflow).
    assert_eq!(reconnect_backoff(0), INITIAL_BACKOFF);
    assert_eq!(reconnect_backoff(1), Duration::from_secs(2));
    assert_eq!(reconnect_backoff(2), Duration::from_secs(4));
    assert_eq!(reconnect_backoff(3), Duration::from_secs(8));
    assert_eq!(reconnect_backoff(4), Duration::from_secs(16));
    assert_eq!(reconnect_backoff(5), MAX_BACKOFF);
    assert_eq!(reconnect_backoff(10), MAX_BACKOFF);
    assert_eq!(reconnect_backoff(u32::MAX), MAX_BACKOFF);

    // Successful invalidation re-reads keep watching without reconnect.
    assert_eq!(resolve_invalidation_read(Some(Ok(&Value::Bool(true)))), (true, false));
    assert_eq!(
        resolve_invalidation_read(Some(Ok(&Value::Value(Box::new(Value::Bool(true)))))),
        (true, false),
    );
    assert_eq!(resolve_invalidation_read(Some(Ok(&Value::Bool(false)))), (false, false));

    // RPC error or timeout on invalidation refresh resets to false and requests reconnect.
    assert_eq!(resolve_invalidation_read(Some(Err(ReadError::Failed))), (false, true));
    assert_eq!(resolve_invalidation_read(None), (false, true));

    // A missing property (#439) is no screen reader on the same connection: no reconnect.
    assert_eq!(resolve_invalidation_read(Some(Err(ReadError::MissingProperty))), (false, false));

    // Cached flag reports true -> false transitions (stream end / error reset) so windows wake.
    let cached = AtomicBool::new(false);
    assert!(update_cached_flag(&cached, true));
    assert!(!update_cached_flag(&cached, true));
    assert!(update_cached_flag(&cached, false));
    assert!(!update_cached_flag(&cached, false));
}

/// An error reply to `Get` named `name`, as zbus turns it into an error for the caller.
#[cfg(all(feature = "accessibility", target_os = "linux", feature = "dbus"))]
fn get_error_reply(name: &str) -> zbus::Error {
    use std::num::NonZeroU32;

    let call = zbus::Message::method_call("/org/a11y/bus", "Get")
        .unwrap()
        .serial(NonZeroU32::new(7).unwrap())
        .build(&("org.a11y.Status", "ScreenReaderEnabled"))
        .unwrap();
    let reply = zbus::Message::error(&call.header(), name)
        .unwrap()
        .build(&("No such property \u{201c}ScreenReaderEnabled\u{201d}",))
        .unwrap();
    zbus::Error::from(reply)
}

/// KDE Plasma's `org.a11y.Bus` has no `ScreenReaderEnabled` and answers `Get` with
/// `InvalidArgs` (#439); other buses say `UnknownProperty`. Both mean no screen reader, on the
/// first read and on a refresh, while every other error, a broken connection or no answer
/// still gives the connection up.
#[cfg(all(feature = "accessibility", target_os = "linux", feature = "dbus"))]
#[test]
fn atspi_watcher_reads_a_missing_property_as_no_screen_reader_and_other_errors_as_failures() {
    use std::sync::Arc;
    use zbus::zvariant::Value;

    use super::unix::status::{ReadError, classify_read_error, resolve_initial_read, resolve_invalidation_read};

    for name in ["org.freedesktop.DBus.Error.InvalidArgs", "org.freedesktop.DBus.Error.UnknownProperty"] {
        let error = get_error_reply(name);
        assert!(matches!(error, zbus::Error::MethodError(..)), "{name}: {error:?}");
        assert_eq!(classify_read_error(&error), ReadError::MissingProperty, "{name}");
    }
    for name in [
        "org.freedesktop.DBus.Error.Failed",
        "org.freedesktop.DBus.Error.ServiceUnknown",
        "org.freedesktop.DBus.Error.NameHasNoOwner",
        "org.freedesktop.DBus.Error.NoReply",
        "org.freedesktop.DBus.Error.Disconnected",
        "org.freedesktop.DBus.Error.UnknownInterface",
        "org.freedesktop.DBus.Error.UnknownMethod",
        "org.freedesktop.DBus.Error.AccessDenied",
        "org.example.InvalidArgs",
    ] {
        assert_eq!(classify_read_error(&get_error_reply(name)), ReadError::Failed, "{name}");
    }

    let fdo = |error: zbus::fdo::Error| zbus::Error::FDO(Box::new(error));
    assert_eq!(classify_read_error(&fdo(zbus::fdo::Error::InvalidArgs("x".into()))), ReadError::MissingProperty);
    assert_eq!(classify_read_error(&fdo(zbus::fdo::Error::UnknownProperty("x".into()))), ReadError::MissingProperty);
    assert_eq!(classify_read_error(&fdo(zbus::fdo::Error::Failed("x".into()))), ReadError::Failed);
    assert_eq!(classify_read_error(&fdo(zbus::fdo::Error::ServiceUnknown("x".into()))), ReadError::Failed);
    let broken = std::io::Error::new(std::io::ErrorKind::BrokenPipe, "failed to read from socket");
    assert_eq!(classify_read_error(&zbus::Error::InputOutput(Arc::new(broken))), ReadError::Failed);
    assert_eq!(classify_read_error(&zbus::Error::InvalidReply), ReadError::Failed);

    // The first read keeps the connection unless it failed.
    assert_eq!(resolve_initial_read(Ok(&Value::Bool(true))), Some(true));
    assert_eq!(resolve_initial_read(Ok(&Value::Value(Box::new(Value::Bool(false))))), Some(false));
    assert_eq!(resolve_initial_read(Ok(&Value::U32(1))), Some(false));
    assert_eq!(resolve_initial_read(Err(ReadError::MissingProperty)), Some(false));
    assert_eq!(resolve_initial_read(Err(ReadError::Failed)), None);

    // A refresh after an invalidation: a missing property stays, a failure reconnects.
    let refresh = |name: &str| resolve_invalidation_read(Some(Err(classify_read_error(&get_error_reply(name)))));
    assert_eq!(refresh("org.freedesktop.DBus.Error.InvalidArgs"), (false, false));
    assert_eq!(refresh("org.freedesktop.DBus.Error.UnknownProperty"), (false, false));
    assert_eq!(refresh("org.freedesktop.DBus.Error.Failed"), (false, true));
    assert_eq!(refresh("org.freedesktop.DBus.Error.ServiceUnknown"), (false, true));
}

#[cfg(all(feature = "accessibility", target_os = "linux", feature = "dbus"))]
#[path = "unix_bus_tests.rs"]
mod bus;
