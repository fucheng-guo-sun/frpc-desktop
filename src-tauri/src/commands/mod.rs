
        "discovery/getScopes" => ApiResponse::success(
            serde_json::to_value(state.discovery.scopes()).unwrap_or(Value::Null),
        ),
        "discovery/start" => {
            let request_id = args
                .as_ref()
                .and_then(|v| v.get("requestId"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let scope_id = args
                .as_ref()
                .and_then(|v| v.get("scopeId"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let network_version = args
                .as_ref()
                .and_then(|v| v.get("networkVersion"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let extra_networks: Vec<String> = args
                .as_ref()
                .and_then(|v| v.get("extraNetworks"))
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            match state
                .discovery
                .start(request_id, scope_id, network_version, &extra_networks)
                .await
            {
                Ok(snapshot) => {
                    ApiResponse::success(serde_json::to_value(snapshot).unwrap_or(Value::Null))
                }
                Err(reason) => ApiResponse::fail_with_data(
                    "B1000",
                    "Discovery could not start",
                    serde_json::json!({"reason": reason}),
                ),
            }
        }
        "discovery/startDeep" => {
            let request_id = args
                .as_ref()
                .and_then(|v| v.get("requestId"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let scope_id = args
                .as_ref()
                .and_then(|v| v.get("scopeId"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let network_version = args
                .as_ref()
                .and_then(|v| v.get("networkVersion"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let target = args
                .as_ref()
                .and_then(|v| v.get("target"))
                .and_then(Value::as_str)
                .and_then(|value| value.parse::<std::net::IpAddr>().ok());
            let extra_networks: Vec<String> = args
                .as_ref()
                .and_then(|v| v.get("extraNetworks"))
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let Some(target) = target else {
                return ApiResponse::fail_with_data(
                    "B1000",
                    "Discovery could not start",
                    serde_json::json!({"reason": "invalidArguments"}),
                );
            };
            match state
                .discovery
                .start_deep(
                    app.clone(),
                    request_id,
                    scope_id,
                    network_version,
                    target,
                    &extra_networks,
                )
                .await
            {
                Ok(snapshot) => {
                    ApiResponse::success(serde_json::to_value(snapshot).unwrap_or(Value::Null))
                }
                Err(reason) => ApiResponse::fail_with_data(
                    "B1000",
                    "Discovery could not start",
                    serde_json::json!({"reason": reason}),
                ),
            }
        }
