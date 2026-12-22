pub mod answer;
pub mod cli;
pub mod export_override;
pub mod mcp;
pub mod preferences;
pub mod protocol;
pub mod schema;
pub mod wire;

pub use answer::{answer_from_ipc_json, answer_to_ipc_json, answer_to_public_json};
pub use cli::{CliKind, CliMethod, CliParam, cli_methods};
pub use export_override::{format_export_override, parse_export_override};
pub use mcp::{
    McpMessage, McpTools, UseProjectArgs, build_mcp_tools, envelope_from_mcp_call,
    mcp_call_failure, mcp_call_success, mcp_error_line, mcp_initialize_result, mcp_progress_line,
    mcp_result_line, mcp_use_project_success, parse_mcp_line, parse_use_project_args,
};
pub use preferences::preferences_patch_from_pairs;
pub use protocol::{
    call_to_json_parts, envelope_from_ipc_line, envelope_from_json, envelope_from_rpc,
    envelope_from_str, error_from_json, error_json, progress_json, request_from_parts,
    request_from_str_parts, request_ipc_json, request_params_json, response_from_ipc_json,
    response_result_public_json, response_to_ipc_json, response_to_public_json,
};
pub use schema::{method_names, method_params, protocol_schema, resolve_ref, schema_for_method};
pub use wire::{
    CliField, CliParamValue, IpcReply, check_raw_json, compact_json, flatten_json_lines,
    instances_json, ipc_error_line, ipc_progress_line, ipc_request_line, ipc_result_line,
    parse_batch_envelopes, parse_ipc_reply, parse_json_text, pretty_answer_json, pretty_json,
    pretty_response_json, request_from_cli_scalar_or_list, request_from_preferences_patch,
    request_params_for_cli, request_params_for_rpc,
};

#[cfg(test)]
mod tests;
