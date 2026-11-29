use std::time::Duration;

use ashpd::desktop::PersistMode;
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType, StartCastOptions};
use ashpd::desktop::{CreateSessionOptions, Session};

use crate::frame::Frame;
use crate::pwlib::{self, Stream};
use crate::source::{Opened, Source};

const CANCEL_POLL: Duration = Duration::from_millis(250);

pub struct PortalSource {
    stream: Option<Stream>,
    session: Option<Session<Screencast>>,
}

fn describe(err: ashpd::Error) -> String {
    match err {
        ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled) => {
            "captura de tela não autorizada no diálogo do sistema".into()
        }
        other => format!("portal de captura de tela: {other}"),
    }
}

async fn until(stopped: &dyn Fn() -> bool) {
    while !stopped() {
        async_io::Timer::after(CANCEL_POLL).await;
    }
}

pub fn open(restore_token: Option<&str>, stopped: &dyn Fn() -> bool) -> Result<Opened, String> {
    let pipewire = pwlib::load().map_err(str::to_string)?;
    let (session, nodes, token, fd) = futures_lite::future::block_on(async {
        let proxy = Screencast::new().await.map_err(describe)?;
        let session = proxy
            .create_session(CreateSessionOptions::default())
            .await
            .map_err(describe)?;
        proxy
            .select_sources(
                &session,
                SelectSourcesOptions::default()
                    .set_cursor_mode(CursorMode::HIDDEN)
                    .set_sources(SourceType::MONITOR)
                    .set_multiple(true)
                    .set_persist_mode(PersistMode::ExplicitlyRevoked)
                    .set_restore_token(restore_token),
            )
            .await
            .map_err(describe)?
            .response()
            .map_err(describe)?;
        let start = async { Some(proxy.start(&session, None, StartCastOptions::default()).await) };
        let cancel = async {
            until(stopped).await;
            None
        };
        let Some(started) = futures_lite::future::or(start, cancel).await else {
            let _ = session.close().await;
            return Err("captura de tela cancelada antes da autorização".to_string());
        };
        let streams = started.map_err(describe)?.response().map_err(describe)?;
        let nodes: Vec<u32> = streams
            .streams()
            .iter()
            .map(|stream| stream.pipe_wire_node_id())
            .collect();
        let token = streams.restore_token().map(str::to_string);
        let fd = proxy
            .open_pipe_wire_remote(&session, Default::default())
            .await
            .map_err(describe)?;
        Ok::<_, String>((session, nodes, token, fd))
    })?;
    if nodes.is_empty() {
        return Err("nenhuma tela selecionada".into());
    }
    let mut source = PortalSource {
        stream: None,
        session: Some(session),
    };
    source.stream = Some(pipewire.start(fd, &nodes)?);
    Ok(Opened {
        source: Box::new(source),
        restore_token: token,
    })
}

impl Source for PortalSource {
    fn backend(&self) -> &'static str {
        "portal-pipewire"
    }

    fn skips_unchanged(&self) -> bool {
        true
    }

    fn grab(&mut self) -> Result<Vec<Option<Frame>>, String> {
        match self.stream.as_mut() {
            Some(stream) => stream.grab(),
            None => Err("a captura de tela foi encerrada pelo sistema".into()),
        }
    }
}

impl Drop for PortalSource {
    fn drop(&mut self) {
        drop(self.stream.take());
        if let Some(session) = self.session.take() {
            let _ = futures_lite::future::block_on(session.close());
        }
    }
}
