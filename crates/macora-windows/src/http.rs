//! Native Windows WinHTTP client (zero external TLS/HTTP dependencies, uses OS certificates).

/// Execute a JSON POST request using Windows `winhttp.dll`.
/// Always run on a background thread so the UI thread never stalls.
#[cfg(windows)]
pub fn post_json(
    url: &str,
    headers: &[(&str, &str)],
    json_body: &str,
) -> Result<(u16, String), String> {
    use crate::window::to_wide_null;
    use core::ffi::c_void;
    use windows::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
        WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen,
        WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData,
        WinHttpReceiveResponse, WinHttpSendRequest,
    };
    use windows_core::{PCWSTR, w};

    let (https, host, port, path) = parse_url(url)?;

    struct HttpHandle(*mut c_void);
    impl Drop for HttpHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    let host_w = to_wide_null(&host);
    let path_w = to_wide_null(&path);

    unsafe {
        let session = WinHttpOpen(
            w!("MACORA/0.1"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err("WinHttpOpen failed".to_string());
        }
        let _session = HttpHandle(session);

        let connect = WinHttpConnect(session, PCWSTR(host_w.as_ptr()), port, 0);
        if connect.is_null() {
            return Err(format!("WinHttpConnect failed for {host}:{port}"));
        }
        let _connect = HttpHandle(connect);

        let flags = if https { WINHTTP_FLAG_SECURE } else { windows::Win32::Networking::WinHttp::WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let req = WinHttpOpenRequest(
            connect,
            w!("POST"),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            core::ptr::null(),
            flags,
        );
        if req.is_null() {
            return Err("WinHttpOpenRequest failed".to_string());
        }
        let _req = HttpHandle(req);

        let mut hdr_buf = String::from("Content-Type: application/json\r\n");
        for (k, v) in headers {
            hdr_buf.push_str(k);
            hdr_buf.push_str(": ");
            hdr_buf.push_str(v);
            hdr_buf.push_str("\r\n");
        }
        let hdr_w: Vec<u16> = hdr_buf.encode_utf16().collect();
        let body_bytes = json_body.as_bytes();

        WinHttpSendRequest(
            req,
            Some(&hdr_w),
            Some(body_bytes.as_ptr().cast()),
            body_bytes.len() as u32,
            body_bytes.len() as u32,
            0,
        )
        .map_err(|e| format!("WinHttpSendRequest failed: {e}"))?;

        WinHttpReceiveResponse(req, core::ptr::null_mut())
            .map_err(|e| format!("WinHttpReceiveResponse failed: {e}"))?;

        let mut status: u32 = 0;
        let mut status_len = core::mem::size_of::<u32>() as u32;
        let _ = WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut status_len,
            core::ptr::null_mut(),
        );

        let mut response = Vec::new();
        loop {
            let mut avail: u32 = 0;
            if WinHttpQueryDataAvailable(req, &mut avail).is_err() || avail == 0 {
                break;
            }
            let chunk_len = avail.min(64 * 1024) as usize;
            let mut chunk = vec![0u8; chunk_len];
            let mut read: u32 = 0;
            if WinHttpReadData(req, chunk.as_mut_ptr().cast(), chunk_len as u32, &mut read).is_err()
                || read == 0
            {
                break;
            }
            response.extend_from_slice(&chunk[..read as usize]);
            if response.len() > 2 * 1024 * 1024 {
                break;
            }
        }

        let text = String::from_utf8_lossy(&response).into_owned();
        Ok((status as u16, text))
    }
}

pub fn parse_url(url: &str) -> Result<(bool, String, u16, String), String> {
    let (https, rest, default_port) = if let Some(r) = url.strip_prefix("https://") {
        (true, r, 443u16)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r, 80u16)
    } else {
        return Err(format!("unsupported URL scheme: {url}"));
    };

    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rfind(':') {
        Some(idx) => {
            let p = authority[idx + 1..]
                .parse::<u16>()
                .map_err(|_| format!("invalid port in URL: {url}"))?;
            (&authority[..idx], p)
        }
        None => (authority, default_port),
    };
    if host.is_empty() {
        return Err(format!("missing host in URL: {url}"));
    }
    Ok((https, host.to_string(), port, path.to_string()))
}

#[cfg(not(windows))]
pub fn post_json(
    _url: &str,
    _headers: &[(&str, &str)],
    _json_body: &str,
) -> Result<(u16, String), String> {
    Err("WinHTTP requires Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_http_and_https_urls() {
        let (https, host, port, path) =
            parse_url("https://api.openai.com/v1/chat/completions").unwrap();
        assert!(https);
        assert_eq!(host, "api.openai.com");
        assert_eq!(port, 443);
        assert_eq!(path, "/v1/chat/completions");

        let (https2, host2, port2, path2) =
            parse_url("http://localhost:11434/api/chat").unwrap();
        assert!(!https2);
        assert_eq!(host2, "localhost");
        assert_eq!(port2, 11434);
        assert_eq!(path2, "/api/chat");
    }
}
