//! Kindle Docs interoperability, based on the MIT-licensed stkclient 0.3.0
//! by Max Johnson. Authentication takes place in the user's browser.
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use openssl::{pkey::PKey, rand::rand_bytes, rsa::Padding, sha::sha256};
use reqwest::{
    Method,
    blocking::{Body, Client},
    redirect::Policy,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{Read, Write},
    process::{Command, Stdio},
    time::Duration,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use url::Url;

use crate::document::Document;

type Result<T> = std::result::Result<T, &'static str>;
const CLIENT_ID: &str = "658490dfb190e494030082836775981fa23be0c2425441860352ba0f55915b43002d";
// The Send to Kindle service expects this wire profile with the device
// registration above. Keep it independent of the COSMIC package metadata.
const PROTOCOL_APP: &str = "ShellExtension";
const PROTOCOL_APP_VERSION: &str = "1.1.1.253";
const PROTOCOL_OS: &str = "MacOSX_10.14.6_x64";
const PROTOCOL_ARCH: &str = "x64";
const ACCEPT_LANGUAGE: &str = "en-US,*";
const REGISTRATION: &str = "https://firs-ta-g7g.amazon.com";
const SERVICE: &str = "https://kd.amazon.com";
pub const NO_CREDENTIALS: &str = "No saved credentials found";
const KEYRING: [&str; 2] = ["application", "io.github.gumbarros.SendToKindle"];

#[derive(Deserialize, Serialize)]
struct Credential {
    device_private_key: String,
    adp_token: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub device_name: String,
    pub device_serial_number: String,
}

pub fn begin_sign_in() -> Result<String> {
    let handler = Command::new("xdg-mime")
        .args(["query", "default", "x-scheme-handler/sendtokindle"])
        .stderr(Stdio::null())
        .output()
        .map_err(|_| "Could not check the desktop sign-in handler")?;
    let handler_id = String::from_utf8_lossy(&handler.stdout);
    let handler_id = handler_id.trim();
    let supported = handler_id == "io.github.gumbarros.SendToKindle.desktop"
        || (cfg!(debug_assertions)
            && handler_id == "io.github.gumbarros.SendToKindle.Debug.desktop");
    if !handler.status.success() || !supported {
        return Err(if cfg!(debug_assertions) {
            "Run python3 scripts/register-debug-handler.py to register the debug link handler."
        } else {
            "Install the desktop launcher and register its sendtokindle link handler before signing in."
        });
    }
    let mut random = [0; 32];
    rand_bytes(&mut random).map_err(|_| "Could not start sign-in")?;
    let verifier = URL_SAFE_NO_PAD.encode(random);
    let mut url = Url::parse("https://www.amazon.com/ap/signin").expect("constant URL");
    url.query_pairs_mut().extend_pairs([
        (
            "openid.claimed_id",
            "http://specs.openid.net/auth/2.0/identifier_select",
        ),
        (
            "openid.identity",
            "http://specs.openid.net/auth/2.0/identifier_select",
        ),
        ("openid.ns", "http://specs.openid.net/auth/2.0"),
        ("openid.ns.oa2", "http://www.amazon.com/ap/ext/oauth/2"),
        ("openid.mode", "checkid_setup"),
        ("openid.oa2.client_id", &format!("device:{CLIENT_ID}")),
        ("openid.oa2.scope", "device_auth_access"),
        ("openid.oa2.response_type", "code"),
        (
            "openid.oa2.code_challenge",
            &URL_SAFE_NO_PAD.encode(sha256(verifier.as_bytes())),
        ),
        ("openid.oa2.code_challenge_method", "S256"),
        (
            "openid.return_to",
            "https://www.amazon.com/sendtokindle/maplanding",
        ),
        (
            "openid.ns.pape",
            "http://specs.openid.net/extensions/pape/1.0",
        ),
        ("openid.pape.max_auth_age", "0"),
        ("accountStatusPolicy", "P1"),
        ("disableLoginPrepopulate", "1"),
        ("openid.assoc_handle", "amzn_device_na"),
        ("pageId", "amzn_device_common_dark"),
    ]);
    open_url(url.as_str())?;
    Ok(verifier)
}

fn open_url(url: &str) -> Result<()> {
    if Command::new("xdg-open")
        .arg(url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
    {
        Ok(())
    } else {
        Err("Could not open the browser")
    }
}

pub fn callback_code(callback: &str) -> Result<String> {
    let url = Url::parse(callback).map_err(|_| "Invalid Amazon sign-in response")?;
    if url.scheme() != "sendtokindle"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err("Invalid Amazon sign-in response");
    }
    let mut codes = url
        .query_pairs()
        .filter(|(key, _)| key == "openid.oa2.authorization_code")
        .map(|(_, value)| value);
    match (codes.next(), codes.next()) {
        (Some(code), None) if !code.is_empty() => Ok(code.into_owned()),
        _ => Err("Amazon sign-in returned no usable authorization code"),
    }
}

fn http() -> Result<Client> {
    Client::builder()
        .redirect(Policy::none())
        .http1_only()
        .retry(reqwest::retry::never())
        .timeout(Duration::from_secs(180))
        .user_agent("Mozilla/5.0")
        .build()
        .map_err(|_| "Could not initialize HTTPS")
}

pub fn finish_sign_in(verifier: String, code: String) -> DeviceList {
    match register(verifier, code) {
        Ok(()) => devices(),
        Err(reason) => DeviceList::Unavailable(reason.into()),
    }
}

fn register(verifier: String, code: String) -> Result<()> {
    match load() {
        Err(NO_CREDENTIALS) => {}
        Err(reason) => return Err(reason),
        Ok(_) => {
            return Err("A device is already registered. Refresh devices or disconnect first.");
        }
    }
    let http = http()?;
    let token: Value = http
        .post("https://api.amazon.com/auth/token")
        .header("x-amzn-identity-auth-domain", "api.amazon.com")
        .header("Accept-Language", "en-US")
        .json(&json!({
            "app_name": "Unknown", "client_domain": "DeviceLegacy", "client_id": CLIENT_ID,
            "code_algorithm": "SHA-256", "code_verifier": verifier,
            "requested_token_type": "access_token", "source_token": code,
            "source_token_type": "authorization_code",
        }))
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .and_then(reqwest::blocking::Response::json)
        .map_err(|_| "Amazon authorization failed. Start a new sign-in.")?;
    let token = token["access_token"]
        .as_str()
        .ok_or("Amazon did not issue an access token")?;
    let mut serial = [0; 16];
    rand_bytes(&mut serial).map_err(|_| "Could not generate a device identifier")?;
    let serial: String = serial.iter().map(|byte| format!("{byte:02X}")).collect();
    let token = quick_xml::escape::escape(token);
    let body = format!(
        concat!(
            "<?xml version='1.0' encoding='UTF-8'?>",
            "<request><parameters><deviceType>A1K6D1WRW0MALS</deviceType>",
            "<deviceSerialNumber>{}</deviceSerialNumber><pid>D21NN3GG</pid>",
            "<authToken>{}</authToken><authTokenType>AccessToken</authTokenType>",
            "<softwareVersion>253</softwareVersion><os_version>{}</os_version>",
            "<device_model>Send to Kindle for COSMIC</device_model></parameters></request>"
        ),
        serial, token, PROTOCOL_OS
    );
    let response = http
        .post(format!("{REGISTRATION}/FirsProxy/registerDeviceWithToken"))
        .header("Content-Type", "text/xml")
        .header("Accept-Language", ACCEPT_LANGUAGE)
        .body(body)
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .and_then(reqwest::blocking::Response::text)
        .map_err(|_| "Amazon device registration failed")?;
    let credential: Credential = quick_xml::de::from_str(&response)
        .map_err(|_| "Amazon did not issue device credentials")?;
    if save(&credential).is_err() {
        return match revoke(&http, &credential) {
            Ok(()) => {
                Err("Could not save credentials to Secret Service. Registration was revoked.")
            }
            Err(_) => {
                Err("Could not save credentials or revoke registration. Check your Amazon devices.")
            }
        };
    }
    Ok(())
}

fn save(credential: &Credential) -> Result<()> {
    let data = serde_json::to_vec(credential).map_err(|_| "Could not encode credentials")?;
    let mut child = Command::new("secret-tool")
        .args(["store", "--label=Send to Kindle for COSMIC"])
        .args(KEYRING)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Secret Service is unavailable")?;
    let written = child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(&data)
        .is_ok();
    if child.wait().is_ok_and(|status| status.success()) && written {
        Ok(())
    } else {
        Err("Could not save credentials to Secret Service")
    }
}

fn load() -> Result<Credential> {
    let output = Command::new("secret-tool")
        .arg("lookup")
        .args(KEYRING)
        .stderr(Stdio::null())
        .output()
        .map_err(|_| "Secret Service is unavailable")?;
    if !output.status.success() {
        return Err(NO_CREDENTIALS);
    }
    serde_json::from_slice(&output.stdout).map_err(|_| "Saved credentials are invalid")
}

fn signed(
    http: &Client,
    credential: &Credential,
    method: Method,
    host: &str,
    path: &str,
    body: String,
) -> Result<reqwest::blocking::RequestBuilder> {
    let key = PKey::private_key_from_pem(credential.device_private_key.as_bytes())
        .and_then(|key| key.rsa())
        .map_err(|_| "Device signing key is invalid")?;
    let date = OffsetDateTime::now_utc()
        .replace_nanosecond(0)
        .map_err(|_| "Invalid clock")?;
    let date = date.format(&Rfc3339).map_err(|_| "Invalid clock")?;
    let digest =
        sha256(format!("{method}\n{path}\n{date}\n{body}\n{}", credential.adp_token).as_bytes());
    let mut signature = vec![0; key.size() as usize];
    let size = key
        .private_encrypt(&digest, &mut signature, Padding::PKCS1)
        .map_err(|_| "Could not sign Amazon request")?;
    Ok(http
        .request(method, format!("{host}{path}"))
        .header(
            "X-ADP-Request-Digest",
            format!("{}:{date}", STANDARD.encode(&signature[..size])),
        )
        .header("X-ADP-Authentication-Token", &credential.adp_token)
        .body(body))
}

#[derive(Debug)]
enum ServiceError {
    Local(&'static str),
    Connection,
    Timeout,
    Http(u16, Option<i64>, Option<String>),
    Amazon(i64),
    InvalidResponse,
}

impl std::fmt::Display for ServiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Local(reason) => f.write_str(reason),
            Self::Connection => f.write_str("could not reach Amazon's service"),
            Self::Timeout => f.write_str("Amazon's service timed out"),
            Self::Http(status @ (401 | 403), _, _) => {
                write!(f, "Amazon refused authorization (HTTP {status})")
            }
            Self::Http(status, code, kind) => {
                write!(f, "Amazon returned HTTP {status}")?;
                if let Some(code) = code {
                    write!(f, " (service status {code})")?;
                }
                if let Some(kind) = kind {
                    write!(f, " · {kind}")?;
                }
                Ok(())
            }
            Self::Amazon(code) => write!(f, "Amazon returned service status {code}"),
            Self::InvalidResponse => f.write_str("Amazon returned an unexpected response"),
        }
    }
}

impl ServiceError {
    fn from_transport(error: reqwest::Error) -> Self {
        if error.is_timeout() {
            Self::Timeout
        } else {
            Self::Connection
        }
    }

    fn definitely_rejected(&self) -> bool {
        matches!(
            self,
            Self::Local(_) | Self::Amazon(_) | Self::Http(400..=499, _, _)
        )
    }
}

fn docs(
    http: &Client,
    credential: &Credential,
    path: &str,
    body: Value,
) -> std::result::Result<Value, ServiceError> {
    service_request(http, credential, SERVICE, path, body, "clientInfo")
}

// Never display raw service messages, which can echo document or account data.
fn http_error(response: reqwest::blocking::Response) -> ServiceError {
    let status = response.status().as_u16();
    let header = response
        .headers()
        .get("x-amzn-errortype")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let mut bytes = Vec::new();
    let _ = response.take(8192).read_to_end(&mut bytes);
    parse_http_error(status, header.as_deref(), &bytes)
}

fn parse_http_error(status: u16, header: Option<&str>, bytes: &[u8]) -> ServiceError {
    let details: Value = serde_json::from_slice(bytes).unwrap_or_default();
    let code = details["statusCode"]
        .as_i64()
        .or_else(|| details["statusCode"].as_str()?.parse().ok());
    let xml = std::str::from_utf8(bytes)
        .ok()
        .and_then(|s| s.split_once("<Code>")?.1.split_once("</Code>").map(|v| v.0));
    let kind = [
        header,
        details["__type"].as_str(),
        details["errorCode"].as_str(),
        details["code"].as_str(),
        details["Code"].as_str(),
        xml,
    ]
    .into_iter()
    .flatten()
    .filter_map(|v| v.split(':').next()?.rsplit('#').next())
    .find(|v| {
        (1..=80).contains(&v.len())
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    })
    .map(str::to_owned);
    let kind = kind.map(|name| {
        if name != "ValidationException" {
            return name;
        }
        // Only show known field names, never values echoed by the service.
        let message = details["message"]
            .as_str()
            .or_else(|| details["Message"].as_str())
            .unwrap_or_default();
        let fields = [
            "author",
            "title",
            "inputFormat",
            "crc32",
            "targetDevices",
            "archive",
            "fileSize",
            "forceConvert",
            "stkToken",
            "sendTimeMillis",
            "outputFormat",
            "deliveryMechanism",
            "clientInfo",
        ];
        let invalid: Vec<_> = fields
            .into_iter()
            .filter(|field| {
                message
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .any(|part| part.eq_ignore_ascii_case(field))
            })
            .collect();
        if invalid.is_empty() {
            name
        } else {
            format!("{name} ({})", invalid.join(", "))
        }
    });
    ServiceError::Http(status, code, kind)
}

fn service_request(
    http: &Client,
    credential: &Credential,
    host: &str,
    path: &str,
    mut body: Value,
    client_info_field: &str,
) -> std::result::Result<Value, ServiceError> {
    let body = service_body(&mut body, client_info_field);
    let response = signed(http, credential, Method::POST, host, path, body)
        .map_err(ServiceError::Local)?
        .header("Accept", "application/json")
        .header("Accept-Language", ACCEPT_LANGUAGE)
        .header("Content-Type", "application/json")
        .send()
        .map_err(ServiceError::from_transport)?;
    if !response.status().is_success() {
        return Err(http_error(response));
    }
    let value: Value = response.json().map_err(|_| ServiceError::InvalidResponse)?;
    checked_response(value)
}

fn service_body(body: &mut Value, client_info_field: &str) -> String {
    body[client_info_field] = json!({
        "appName": PROTOCOL_APP,
        "appVersion": PROTOCOL_APP_VERSION,
        "os": PROTOCOL_OS,
        "osArchitecture": PROTOCOL_ARCH,
    });
    // Sign exactly the JSON bytes that will be sent.
    format!("{body:#}")
}

fn checked_response(value: Value) -> std::result::Result<Value, ServiceError> {
    match value["statusCode"].as_i64() {
        Some(0) => Ok(value),
        Some(code) => Err(ServiceError::Amazon(code)),
        None => Err(ServiceError::InvalidResponse),
    }
}

#[derive(Clone)]
pub enum DeviceList {
    SignedOut,
    Registered(std::result::Result<Vec<Device>, String>),
    Unavailable(String),
}

fn list_devices(
    http: &Client,
    credential: &Credential,
) -> std::result::Result<Vec<Device>, String> {
    let modern = docs(
        http,
        credential,
        "/import/kindle-doc/get-device-list",
        json!({}),
    );
    resolve_device_list(modern, || {
        service_request(
            http,
            credential,
            "https://stkservice.amazon.com",
            "/GetListOfOwnedDevices",
            json!({}),
            "ClientInfo",
        )
    })
}

fn resolve_device_list(
    modern: std::result::Result<Value, ServiceError>,
    legacy: impl FnOnce() -> std::result::Result<Value, ServiceError>,
) -> std::result::Result<Vec<Device>, String> {
    let value = match modern {
        // The Windows client supports separate rollouts for listing and for sending.
        // Only retry this read-only lookup on the legacy route.
        Err(error @ ServiceError::Http(400 | 404 | 405 | 410 | 501, _, _)) => {
            legacy().map_err(|legacy| {
                format!("Kindle Docs device listing: {error}; legacy device listing: {legacy}")
            })?
        }
        result => result.map_err(|error| format!("Kindle Docs device listing: {error}"))?,
    };
    serde_json::from_value(value["ownedDevices"].clone())
        .map_err(|_| "Amazon returned an invalid Kindle device list".into())
}

pub fn devices() -> DeviceList {
    match load() {
        Ok(credential) => DeviceList::Registered(
            http()
                .map_err(str::to_owned)
                .and_then(|http| list_devices(&http, &credential)),
        ),
        Err(NO_CREDENTIALS) => DeviceList::SignedOut,
        Err(reason) => DeviceList::Unavailable(reason.into()),
    }
}

fn revoke(http: &Client, credential: &Credential) -> Result<()> {
    let response = signed(
        http,
        credential,
        Method::GET,
        REGISTRATION,
        "/FirsProxy/disownFiona?contentDeleted=false",
        String::new(),
    )?
    .send()
    .map_err(|_| "Amazon did not confirm deregistration")?;
    if !response.status().is_success() {
        return Err("Amazon did not confirm deregistration");
    }
    Ok(())
}

pub fn disconnect() -> Result<()> {
    revoke(&http()?, &load()?)?;
    if Command::new("secret-tool")
        .arg("clear")
        .args(KEYRING)
        .status()
        .is_ok_and(|status| status.success())
    {
        Ok(())
    } else {
        Err("Amazon deregistered the device, but clearing the saved credential failed")
    }
}

#[derive(Clone, Debug)]
pub enum Outcome {
    Accepted,
    Failed(String),
    Unknown,
}

#[derive(Clone, Copy)]
pub enum Stage {
    Preparing,
    Uploading,
    Submitting,
}

pub fn send(
    doc: Document,
    targets: Vec<String>,
    archive: bool,
    convert_pdf: bool,
    report: impl Fn(Stage),
) -> Outcome {
    let outcome = send_document(&doc, &targets, archive, convert_pdf, report);
    match outcome {
        Ok(outcome) => outcome,
        Err(error) => Outcome::Failed(error),
    }
}

#[derive(Clone, Copy)]
enum DeliveryRoute {
    KindleDocs,
    Legacy,
}

impl DeliveryRoute {
    fn request(
        self,
        http: &Client,
        credential: &Credential,
        modern: &str,
        legacy: &str,
        body: Value,
    ) -> std::result::Result<Value, ServiceError> {
        match self {
            Self::KindleDocs => docs(http, credential, modern, body),
            Self::Legacy => service_request(
                http,
                credential,
                "https://stkservice.amazon.com",
                legacy,
                body,
                "ClientInfo",
            ),
        }
    }
}

fn send_document(
    doc: &Document,
    targets: &[String],
    archive: bool,
    convert_pdf: bool,
    report: impl Fn(Stage),
) -> std::result::Result<Outcome, String> {
    let http = http()?;
    let credential = load()?;
    let attempt = |route| {
        upload_and_submit(
            &http,
            &credential,
            doc,
            targets,
            archive,
            convert_pdf,
            &report,
            route,
        )
    };
    let error = match attempt(DeliveryRoute::KindleDocs)? {
        Ok(_) => return Ok(Outcome::Accepted),
        Err(error) => error,
    };
    let allow_legacy = legacy_delivery_allowed(&error, convert_pdf && input_format(doc) == "PDF");
    if !allow_legacy {
        return Ok(delivery_outcome(error, "Kindle Docs · Submit document"));
    }
    match attempt(DeliveryRoute::Legacy) {
        Ok(Ok(_)) => Ok(Outcome::Accepted),
        Ok(Err(legacy)) => Ok(delivery_outcome(
            legacy,
            &format!("Kindle Docs · Submit document: {error}; legacy delivery"),
        )),
        Err(legacy) => Err(format!(
            "Kindle Docs · Submit document: {error}; legacy delivery: {legacy}"
        )),
    }
}

fn legacy_delivery_allowed(error: &ServiceError, pdf_conversion: bool) -> bool {
    !pdf_conversion && matches!(error, ServiceError::Http(400 | 404 | 405 | 410 | 501, _, _))
}

fn delivery_outcome(error: ServiceError, route: &str) -> Outcome {
    if error.definitely_rejected() {
        Outcome::Failed(format!("{route}: {error}"))
    } else {
        Outcome::Unknown
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "one attempt shares the batch options and credentials"
)]
fn upload_and_submit(
    http: &Client,
    credential: &Credential,
    doc: &Document,
    targets: &[String],
    archive: bool,
    convert_pdf: bool,
    report: &impl Fn(Stage),
    route: DeliveryRoute,
) -> std::result::Result<std::result::Result<Value, ServiceError>, String> {
    report(Stage::Preparing);
    let file = File::open(&doc.path).map_err(|_| "Could not open the document")?;
    let metadata = file
        .metadata()
        .map_err(|_| "Could not read document size")?;
    if !metadata.is_file() || metadata.len() != doc.size {
        return Err("The file changed. Remove it and add it again.".into());
    }
    let service = match route {
        DeliveryRoute::KindleDocs => "Kindle Docs",
        DeliveryRoute::Legacy => "Legacy",
    };
    let upload = route
        .request(
            http,
            credential,
            "/import/upload-url",
            "/GetUploadUrl",
            json!({"fileSize": doc.size}),
        )
        .map_err(|error| format!("{service} · Prepare upload: {error}"))?;
    let token = upload["stkToken"].as_str().ok_or("Missing upload token")?;
    let url = Url::parse(upload["uploadUrl"].as_str().ok_or("Missing upload URL")?)
        .map_err(|_| "Invalid upload URL")?;
    if !valid_upload_url(&url) {
        return Err("Amazon returned an unexpected upload host".into());
    }
    report(Stage::Uploading);
    let response = http
        .put(url)
        .header("Accept-Language", ACCEPT_LANGUAGE)
        .body(Body::sized(file.take(doc.size), doc.size))
        .send()
        .map_err(ServiceError::from_transport)
        .map_err(|error| format!("Document upload: {error}"))?;
    if !response.status().is_success() {
        return Err(format!("{service} · Upload file: {}", http_error(response)));
    }

    report(Stage::Submitting);
    let body = submission(doc, targets, archive, convert_pdf, token, route);
    Ok(route.request(
        http,
        credential,
        "/import/kindle-doc/send-to-kindle",
        "/SendToKindle",
        body,
    ))
}

fn input_format(doc: &Document) -> String {
    doc.path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_uppercase()
}

fn submission(
    doc: &Document,
    targets: &[String],
    archive: bool,
    convert_pdf: bool,
    token: &str,
    route: DeliveryRoute,
) -> Value {
    let format = input_format(doc);
    let mut metadata = json!({"crc32": 0, "inputFormat": format, "title": doc.title.trim()});
    // Match the desktop client: an absent author is distinct from an empty string.
    let author = doc.author.trim();
    if !author.is_empty() {
        metadata["author"] = json!(author);
    }
    match route {
        DeliveryRoute::KindleDocs => json!({
            "documentMetadata": metadata,
            "archive": archive, "fileSize": doc.size, "forceConvert": convert_pdf && format == "PDF",
            "sendTimeMillis": (OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64,
            "shouldExtractWebContent": false, "stkToken": token, "targetDevices": targets,
        }),
        DeliveryRoute::Legacy => json!({
            "DocumentMetadata": metadata, "archive": archive, "deliveryMechanism": "WIFI",
            "outputFormat": "MOBI", "stkToken": token, "targetDevices": targets,
        }),
    }
}

fn valid_upload_url(url: &Url) -> bool {
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    if host == "zme-caps.amazon.com" {
        return true;
    }
    let Some(prefix) = host.strip_suffix(".amazonaws.com") else {
        return false;
    };
    prefix
        .split('.')
        .any(|label| label == "s3" || label.starts_with("s3-"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_lookup_uses_the_reference_wire_profile_on_both_routes() {
        let profile = json!({
            "appName": "ShellExtension",
            "appVersion": "1.1.1.253",
            "os": "MacOSX_10.14.6_x64",
            "osArchitecture": "x64",
        });
        for key in ["clientInfo", "ClientInfo"] {
            let body = service_body(&mut json!({}), key);
            let parsed: Value = serde_json::from_str(&body).unwrap();
            assert_eq!(parsed.as_object().unwrap().len(), 1);
            assert_eq!(parsed[key], profile);
        }
    }

    #[test]
    fn http_errors_show_codes_without_raw_messages() {
        let err = parse_http_error(
            400,
            None,
            br#"{"__type":"aws#ValidationException","statusCode":"7","message":"private"}"#,
        );
        assert_eq!(
            err.to_string(),
            "Amazon returned HTTP 400 (service status 7) · ValidationException"
        );
        assert!(
            parse_http_error(400, None, b"<Error><Code>BadDigest</Code></Error>")
                .to_string()
                .contains("BadDigest")
        );
        assert_eq!(
            parse_http_error(400, Some("private data"), b"invalid").to_string(),
            "Amazon returned HTTP 400"
        );
    }

    #[test]
    fn bad_request_tries_legacy_device_lookup() {
        let devices = resolve_device_list(Err(ServiceError::Http(400, Some(7), None)), || {
            Ok(json!({"ownedDevices": [{"deviceName": "Reader", "deviceSerialNumber": "device"}]}))
        })
        .unwrap();
        assert_eq!(devices[0].device_name, "Reader");

        let error = resolve_device_list(Err(ServiceError::Http(400, Some(7), None)), || {
            Err(ServiceError::Http(403, None, None))
        })
        .unwrap_err();
        assert!(error.contains("HTTP 400 (service status 7)"));
        assert!(error.contains("HTTP 403"));
    }

    #[test]
    fn authorization_failure_stops_device_lookup() {
        let error = resolve_device_list(Err(ServiceError::Http(403, None, None)), || {
            panic!("legacy lookup must not run after authorization fails")
        })
        .unwrap_err();
        assert!(error.contains("refused authorization"));
    }

    #[test]
    fn accepts_only_the_desktop_callback_with_one_code() {
        assert_eq!(callback_code("sendtokindle://www.amazon.com/sendtokindle/maplanding?openid.oa2.authorization_code=a").unwrap(), "a");
        assert!(
            callback_code(
                "https://www.amazon.com/sendtokindle/maplanding?openid.oa2.authorization_code=a"
            )
            .is_err()
        );
        assert!(
            callback_code(
                "sendtokindle://?openid.oa2.authorization_code=a&openid.oa2.authorization_code=b"
            )
            .is_err()
        );
    }

    #[test]
    fn registration_response_reads_only_required_fields() {
        let response = "<response><device_private_key>example key</device_private_key><name>Reader</name><adp_token>token&amp;value</adp_token></response>";
        let credential: Credential = quick_xml::de::from_str(response).unwrap();
        assert_eq!(credential.device_private_key, "example key");
        assert_eq!(credential.adp_token, "token&value");
        assert!(quick_xml::de::from_str::<Credential>("<response/>").is_err());
    }

    #[test]
    fn pdf_author_is_optional_on_both_routes() {
        let mut doc = Document {
            path: "teste.pdf".into(),
            title: "teste".into(),
            author: String::new(),
            size: 18810,
        };
        for (route, key) in [
            (DeliveryRoute::KindleDocs, "documentMetadata"),
            (DeliveryRoute::Legacy, "DocumentMetadata"),
        ] {
            for archive in [true, false] {
                for author in ["", "  ", " A. Reader "] {
                    doc.author = author.into();
                    let body = submission(&doc, &["reader".into()], archive, false, "test", route);
                    assert_eq!(body["archive"], archive);
                    assert_eq!(body[key]["inputFormat"], "PDF");
                    assert_eq!(
                        body[key].get("author"),
                        (!author.trim().is_empty()).then_some(&json!("A. Reader"))
                    );
                }
            }
        }
    }

    #[test]
    fn validation_errors_report_fields_without_values() {
        let error=parse_http_error(400,None,br#"{"__type":"ValidationException","message":"Value 'private' at 'documentMetadata.author' failed validation"}"#);
        assert_eq!(
            error.to_string(),
            "Amazon returned HTTP 400 · ValidationException (author)"
        );
    }

    #[test]
    fn maps_metadata_and_explicit_targets() {
        let doc = Document {
            path: "example.PDF".into(),
            title: " Example ".into(),
            author: "A. Reader".into(),
            size: 42,
        };
        let request = submission(
            &doc,
            &["device-1".into()],
            false,
            true,
            "test-upload-token",
            DeliveryRoute::KindleDocs,
        );
        assert_eq!(request["documentMetadata"]["crc32"], 0);
        assert_eq!(request["targetDevices"], json!(["device-1"]));
        assert_eq!(request["documentMetadata"]["title"], "Example");
        assert_eq!(request["documentMetadata"]["author"], "A. Reader");
        assert_eq!(request["documentMetadata"]["inputFormat"], "PDF");
        assert_eq!(request["archive"], false);
        assert_eq!(request["forceConvert"], true);
        assert_eq!(request["fileSize"], 42);
    }

    #[test]
    fn legacy_delivery_uses_its_own_schema_and_requires_an_explicit_rejection() {
        let doc = Document {
            path: "book.epub".into(),
            title: "Book".into(),
            author: String::new(),
            size: 28,
        };
        let request = submission(
            &doc,
            &["reader".into()],
            true,
            false,
            "test-upload-token",
            DeliveryRoute::Legacy,
        );
        assert_eq!(request["DocumentMetadata"]["crc32"], 0);
        assert_eq!(request["DocumentMetadata"]["inputFormat"], "EPUB");
        assert_eq!(request["outputFormat"], "MOBI");
        assert_eq!(request["deliveryMechanism"], "WIFI");
        assert!(legacy_delivery_allowed(
            &ServiceError::Http(400, None, None),
            false
        ));
        assert!(!legacy_delivery_allowed(
            &ServiceError::Http(400, None, None),
            true
        ));
        assert!(!legacy_delivery_allowed(&ServiceError::Timeout, false));
    }

    #[test]
    fn ambiguous_service_response_remains_unknown() {
        assert!(matches!(
            checked_response(json!({})),
            Err(ServiceError::InvalidResponse)
        ));
        assert!(matches!(
            checked_response(json!({"statusCode": 1})),
            Err(ServiceError::Amazon(1))
        ));
        assert!(checked_response(json!({"statusCode": 0})).is_ok());
    }

    #[test]
    fn only_uses_https_amazon_upload_hosts() {
        assert!(valid_upload_url(
            &Url::parse("https://bucket.s3.us-east-1.amazonaws.com/file").unwrap()
        ));
        assert!(!valid_upload_url(
            &Url::parse("https://s3.amazonaws.com.example/file").unwrap()
        ));
        assert!(!valid_upload_url(
            &Url::parse("http://s3.amazonaws.com/file").unwrap()
        ));
    }
}
