
// --- DIAGNOSTICS ---
"diagnostics/export" => {
    let Some(val) = args else {
        return ApiResponse::internal_error("Missing arguments for diagnostics/export");
    };
    let request = match serde_json::from_value::<ExportRequest>(val) {
        Ok(request) => request,
        Err(e) => {
            return ApiResponse::fail(
                "B1000",
                format!("Invalid diagnostics payload: {}", e),
            )
        }
    };
    let paths = DiagnosticsPaths {
        config_dir: state.config_dir.clone(),
        log_dir: state.log_dir.clone(),
        app_log_path: state.app_log_path.clone(),
        downloads_dir: dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from(".")),
    };
    match run_export(app.clone(), &state.db, &state.runtime, paths, request).await {
        Ok(result) => {
            ApiResponse::success(serde_json::to_value(result).unwrap_or(Value::Null))
        }
        Err(message) if message == "Tunnel not found" => {
            ApiResponse::fail("B1008", message)
        }
        Err(message) => ApiResponse::internal_error(message),
    }
}
