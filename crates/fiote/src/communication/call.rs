//! Optional direct audio path. Each turn carries its own permitted context.
//! Dropping the future closes the socket. There is no implicit upload on join,
//! tool schema, server-side conversation reuse or shared provider credential.
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::{
    Message, client::IntoClientRequest, protocol::WebSocketConfig,
};
use url::Url;

pub struct Endpoint {
    pub address: String,
    pub model: String,
    pub key_variable: String,
}

pub struct Turn {
    pub instructions: String,
    pub text: String,
    pub images: Vec<String>,
    /// Normalized mono 16 kHz microphone samples. Empty for chat and handoffs.
    pub samples: Vec<f32>,
    pub speak: bool,
}

pub struct Answer {
    pub text: String,
    pub streamed: bool,
}

impl Endpoint {
    pub fn validate(&self) -> Result<Url, String> {
        let url =
            Url::parse(self.address.trim()).map_err(|_| "Enter a complete call endpoint URL.")?;
        let local = matches!(url.host(), Some(url::Host::Ipv4(ip)) if ip.is_loopback())
            || matches!(url.host(), Some(url::Host::Ipv6(ip)) if ip.is_loopback())
            || url.host_str() == Some("localhost");
        if !url.has_host()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || url.query().is_some()
            || !(matches!(url.scheme(), "https" | "wss")
                || local && matches!(url.scheme(), "http" | "ws"))
        {
            return Err(
                "Use HTTPS or WSS, or HTTP or WS on loopback. Omit keys and query parameters."
                    .into(),
            );
        }
        if self.model.trim().is_empty()
            || self.model.len() > 256
            || self.model.chars().any(char::is_control)
        {
            return Err("Choose the audio model served at this endpoint.".into());
        }
        let key = &self.key_variable;
        if !key.is_empty()
            && (!key.starts_with("LINCE_CALL_")
                || key.starts_with("LINCE_CALL_TURN")
                || key.len() > 128
                || !key
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'))
        {
            return Err(
                "Enter a LINCE_CALL_… environment variable name. Never paste an API key.".into(),
            );
        }
        Ok(url)
    }

    pub async fn answer(
        &self,
        turn: Turn,
        audio: impl FnMut(Vec<i16>) -> Result<(), String>,
    ) -> Result<Answer, String> {
        tokio::time::timeout(
            std::time::Duration::from_secs(180),
            self.exchange(turn, audio),
        )
        .await
        .map_err(|_| "The call endpoint did not finish in time.".to_string())?
    }

    async fn exchange(
        &self,
        turn: Turn,
        audio: impl FnMut(Vec<i16>) -> Result<(), String>,
    ) -> Result<Answer, String> {
        let url = self.validate()?;
        let key = if self.key_variable.is_empty() {
            None
        } else {
            Some(crate::config::Secret(
                std::env::var(&self.key_variable)
                    .ok()
                    .filter(|value| {
                        !value.trim().is_empty() && !value.chars().any(char::is_control)
                    })
                    .ok_or("The call key variable is missing or invalid.")?,
            ))
        };
        if matches!(url.scheme(), "ws" | "wss") {
            return self.realtime(url, key.as_ref(), turn, audio).await;
        }
        let body = self.http_body(&turn)?;
        let mut request = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .map_err(|_| "Cannot initialize the call connection.")?
            .post(url)
            .json(&body);
        if let Some(key) = key {
            request = request.bearer_auth(&key.0);
        }
        let mut response = request
            .send()
            .await
            .map_err(|_| "Cannot reach the call endpoint.")?;
        if !response.status().is_success() {
            return Err(format!(
                "Call endpoint returned HTTP {}.",
                response.status()
            ));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| "Call response interrupted.")?
        {
            if bytes.len() + chunk.len() > 512 * 1024 {
                return Err("Call reply is too large.".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        let data: Value =
            serde_json::from_slice(&bytes).map_err(|_| "Expected a chat completions response.")?;
        let text = data
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .ok_or("The call model returned no text.")?;
        Ok(Answer {
            text: text.into(),
            streamed: false,
        })
    }

    fn http_body(&self, turn: &Turn) -> Result<Value, String> {
        let mut content = vec![json!({"type":"text","text":turn.text})];
        if !turn.samples.is_empty() {
            let mut wav = std::io::Cursor::new(Vec::new());
            let mut writer = hound::WavWriter::new(
                &mut wav,
                hound::WavSpec {
                    channels: 1,
                    sample_rate: 16_000,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                },
            )
            .map_err(|e| e.to_string())?;
            for s in &turn.samples {
                writer.write_sample(pcm(*s)).map_err(|e| e.to_string())?;
            }
            writer.finalize().map_err(|e| e.to_string())?;
            content.push(json!({"type":"input_audio","input_audio":{"data":BASE64.encode(wav.into_inner()),"format":"wav"}}));
        }
        for image in &turn.images {
            content.push(json!({"type":"image_url","image_url":{"url":format!("data:image/jpeg;base64,{image}")}}));
        }
        Ok(
            json!({"model":self.model,"messages":[{"role":"system","content":turn.instructions},{"role":"user","content":content}]}),
        )
    }

    async fn realtime(
        &self,
        mut url: Url,
        key: Option<&crate::config::Secret>,
        turn: Turn,
        mut audio: impl FnMut(Vec<i16>) -> Result<(), String>,
    ) -> Result<Answer, String> {
        url.query_pairs_mut().append_pair("model", &self.model);
        let mut request = url
            .as_str()
            .into_client_request()
            .map_err(|_| "Invalid realtime address.")?;
        if let Some(key) = key {
            let value = format!("Bearer {}", key.0)
                .parse()
                .map_err(|_| "Invalid call credential.")?;
            request.headers_mut().insert("authorization", value);
        }
        let config = WebSocketConfig::default()
            .max_message_size(Some(2 * 1024 * 1024))
            .max_frame_size(Some(2 * 1024 * 1024));
        let (mut socket, _) =
            tokio_tungstenite::connect_async_with_config(request, Some(config), false)
                .await
                .map_err(|_| "Cannot open the realtime audio connection.")?;
        let modality = if turn.speak { "audio" } else { "text" };
        let mut messages = vec![json!({"type":"session.update","session":{
            "type":"realtime","instructions":turn.instructions,"output_modalities":[modality],
            "audio":{"input":{"format":{"type":"audio/pcm","rate":24000},"turn_detection":null}}
        }})];
        let mut parts = vec![json!({"type":"input_text","text":turn.text})];
        for picture in turn.images {
            parts.push(json!({"type":"input_image","image_url":format!("data:image/jpeg;base64,{picture}")}));
        }
        messages.push(json!({"type":"conversation.item.create","item":{"type":"message","role":"user","content":parts}}));
        if !turn.samples.is_empty() {
            for samples in turn.samples.chunks(3200) {
                let bytes: Vec<_> = samples
                    .chunks(2)
                    .flat_map(|p| {
                        let a = p[0];
                        let b = *p.last().unwrap_or(&a);
                        [pcm(a), pcm((a + b) * 0.5), pcm(b)]
                            .into_iter()
                            .flat_map(i16::to_le_bytes)
                    })
                    .collect();
                messages
                    .push(json!({"type":"input_audio_buffer.append","audio":BASE64.encode(bytes)}));
            }
            messages.push(json!({"type":"input_audio_buffer.commit"}));
        }
        messages.push(json!({"type":"response.create"}));
        for event in messages {
            socket
                .send(Message::Text(event.to_string().into()))
                .await
                .map_err(|_| "Cannot send realtime turn.")?;
        }
        let mut text = String::new();
        let mut count = 0;
        while let Some(event) = socket.next().await {
            let Message::Text(data) = event.map_err(|_| "Realtime stream interrupted.")? else {
                continue;
            };
            let v: Value = serde_json::from_str(&data).map_err(|_| "Invalid realtime response.")?;
            let delta = v["delta"].as_str().unwrap_or_default();
            match v["type"].as_str().unwrap_or_default() {
                "response.output_audio.delta" if turn.speak => {
                    let bytes = BASE64
                        .decode(delta)
                        .map_err(|_| "Invalid realtime audio.")?;
                    count += bytes.len();
                    if count > 90 * 48_000 || bytes.len() % 2 != 0 {
                        return Err("Unsupported call audio length.".into());
                    }
                    audio(
                        bytes
                            .chunks_exact(2)
                            .map(|s| i16::from_le_bytes([s[0], s[1]]))
                            .collect(),
                    )?;
                }
                "response.output_audio_transcript.delta" | "response.output_text.delta" => {
                    text.push_str(delta)
                }
                "response.output_audio_transcript.done" if text.is_empty() => {
                    text.push_str(v["transcript"].as_str().unwrap_or_default())
                }
                "response.output_text.done" if text.is_empty() => {
                    text.push_str(v["text"].as_str().unwrap_or_default())
                }
                "error" => return Err(
                    "Realtime model rejected the turn. Check the model and supported modalities."
                        .into(),
                ),
                "response.done" if v["response"]["status"] == "completed" => {
                    return Ok(Answer {
                        text,
                        streamed: count > 0,
                    });
                }
                "response.done" => return Err("Realtime response did not finish.".into()),
                _ => {}
            }
            if text.len() > 65_536 {
                return Err("Realtime reply exceeds 64 KiB.".into());
            }
        }
        Err("Realtime endpoint closed before the reply finished.".into())
    }
}

fn pcm(s: f32) -> i16 {
    (s.clamp(-1., 1.) * 32767.) as i16
}

#[cfg(test)]
mod tests {
    use super::*;
    fn endpoint(address: &str) -> Endpoint {
        Endpoint {
            address: address.into(),
            model: "local".into(),
            key_variable: String::new(),
        }
    }
    #[test]
    fn direct_audio_uses_wav_and_never_invents_audio_for_chat() {
        let ep = endpoint("http://127.0.0.1:8080/v1/chat/completions");
        assert!(ep.validate().is_ok());
        let mut turn = Turn {
            instructions: "role".into(),
            text: "question".into(),
            images: vec![],
            samples: vec![],
            speak: false,
        };
        assert_eq!(
            ep.http_body(&turn).unwrap()["messages"][1]["content"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        turn.samples = vec![0.5; 160];
        let body = ep.http_body(&turn).unwrap();
        let data = body["messages"][1]["content"][1]["input_audio"]["data"]
            .as_str()
            .unwrap();
        assert!(BASE64.decode(data).unwrap().starts_with(b"RIFF"));
    }
    #[tokio::test]
    async fn missing_call_credentials_stop_before_http_or_realtime() {
        for address in ["http://127.0.0.1:1/turn", "ws://127.0.0.1:1/realtime"] {
            let mut ep = endpoint(address);
            ep.key_variable = format!("LINCE_CALL_UNSET_TEST_{}", std::process::id());
            let turn = Turn {
                instructions: String::new(),
                text: "question".into(),
                samples: vec![],
                images: vec![],
                speak: false,
            };
            let result = ep.answer(turn, |_| panic!("Unrequested playback")).await;
            assert!(matches!(result, Err(e) if e.contains("key variable")));
        }
    }

    #[tokio::test]
    #[ignore = "Sends the selected consented WAV to an explicitly configured audio endpoint and may incur usage"]
    async fn configured_call_endpoint_accepts_a_real_clip_without_playback() {
        let ep = Endpoint {
            address: std::env::var("LINCE_CALL_TEST_URL").unwrap(),
            model: std::env::var("LINCE_CALL_TEST_MODEL").unwrap(),
            key_variable: std::env::var("LINCE_CALL_TEST_KEY_VARIABLE").unwrap_or_default(),
        };
        let wav = std::fs::read(std::env::var_os("LINCE_CALL_TEST_WAV").unwrap()).unwrap();
        let samples = crate::speech::decode_audio(&BASE64.encode(wav)).unwrap();
        let turn = Turn {
            instructions: "Answer the spoken question in a short sentence.".into(),
            text: String::new(),
            samples,
            images: vec![],
            speak: false,
        };
        let result = ep.answer(turn, |_| panic!("Unrequested playback")).await;
        assert!(result.is_ok_and(|a| !a.streamed && !a.text.trim().is_empty()));
    }

    #[test]
    fn call_models_cannot_export_other_credentials() {
        for url in [
            "ws://remote.invalid",
            "http://example.org",
            "https://me:pw@example.org",
            "https://example.org/?key=secret",
        ] {
            assert!(endpoint(url).validate().is_err());
        }
        let mut ep = endpoint("wss://example.org/realtime");
        assert!(ep.validate().is_ok());
        ep.key_variable = "LINCE_MCP_TOKEN".into();
        assert!(ep.validate().is_err());
    }

    #[tokio::test]
    async fn realtime_turn_commits_audio_streams_voice_and_keeps_a_transcript() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ep = endpoint(&format!("ws://{}/realtime", listener.local_addr().unwrap()));
        let server = async {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = tokio_tungstenite::accept_async(stream).await.unwrap();
            for expected in [
                "session.update",
                "conversation.item.create",
                "input_audio_buffer.append",
                "input_audio_buffer.commit",
                "response.create",
            ] {
                let raw = stream.next().await.unwrap().unwrap().into_text().unwrap();
                let body: Value = serde_json::from_str(&raw).unwrap();
                assert_eq!(body["type"], expected);
                if expected == "session.update" {
                    assert_eq!(body["session"]["output_modalities"], json!(["audio"]));
                    assert!(body["session"].get("tools").is_none());
                }
                if expected == "input_audio_buffer.append" {
                    assert_eq!(
                        BASE64
                            .decode(body["audio"].as_str().unwrap())
                            .unwrap()
                            .len(),
                        9600
                    );
                }
            }
            for event in [
                json!({"type":"response.output_audio.delta","delta":BASE64.encode([1,0,255,255])}),
                json!({"type":"response.output_audio_transcript.delta","delta":"hello"}),
                json!({"type":"response.done","response":{"status":"completed"}}),
            ] {
                stream
                    .send(Message::Text(event.to_string().into()))
                    .await
                    .unwrap();
            }
        };
        let turn = Turn {
            instructions: "call".into(),
            text: "request".into(),
            images: vec![],
            samples: vec![0.2; 3200],
            speak: true,
        };
        let mut heard = Vec::new();
        let client = ep.answer(turn, |pcm| {
            heard.extend(pcm);
            Ok(())
        });
        let (_, answer) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            tokio::join!(server, client)
        })
        .await
        .unwrap();
        let answer = answer.unwrap();
        assert!(answer.streamed);
        assert_eq!(answer.text, "hello");
        assert_eq!(heard, vec![1, -1]);
    }
}
