use super::{Cancelled, Receiver, Wire};
use crate::transfer::*;
use serde_json::json;
use tokio::sync::mpsc;

struct Progress {
    name: String,
    upload: bool,
    percent: Option<u8>,
    reported: u64,
}

impl Progress {
    fn new(name: impl Into<String>, upload: bool) -> Self {
        Self {
            name: name.into(),
            upload,
            percent: None,
            reported: 0,
        }
    }

    fn step(&mut self, transferred: u64, total: u64) -> Option<TransferEvent> {
        let next = ((u128::from(transferred) * 100) / u128::from(total.max(1))).min(100) as u8;
        if self.percent == Some(next)
            && transferred < total
            && transferred.saturating_sub(self.reported) < 1024 * 1024
        {
            return None;
        }
        self.percent = Some(next);
        self.reported = transferred;
        Some(TransferEvent::Progress {
            name: self.name.clone(),
            transferred,
            total,
            upload: self.upload,
        })
    }
}

impl Wire {
    pub async fn client(
        self,
        root: PathBuf,
        commands: mpsc::Receiver<Transfer>,
        on_event: impl FnMut(TransferEvent) -> bool,
    ) -> Result<()> {
        self.client_with_clipboard(root, Clipboard::for_viewer(), commands, on_event)
            .await
    }

    pub(super) async fn client_with_clipboard(
        mut self,
        root: PathBuf,
        clipboard: Clipboard,
        mut commands: mpsc::Receiver<Transfer>,
        mut on_event: impl FnMut(TransferEvent) -> bool,
    ) -> Result<()> {
        let mut receiver = Receiver::new(root, clipboard);
        while let Some(cmd) = commands.recv().await {
            let event = match self.run(&mut receiver, cmd, &mut on_event).await {
                Ok(event) => event,
                Err(err) => {
                    receiver.batch.clear();
                    if !self.channel.is_open() {
                        return Err(err);
                    }
                    if !err.is::<Cancelled>() {
                        let _ = self.message(json!({"type":"error"})).await;
                    }
                    TransferEvent::Error(err.to_string())
                }
            };
            if !on_event(event) {
                break;
            }
        }
        Ok(())
    }

    async fn run(
        &mut self,
        receiver: &mut Receiver,
        cmd: Transfer,
        on_event: &mut impl FnMut(TransferEvent) -> bool,
    ) -> Result<TransferEvent> {
        let result = match cmd {
            Transfer::List => {
                self.message(json!({"type":"list"})).await?;
                let mut list = Vec::new();
                loop {
                    let data = self.reply("items").await?;
                    let entries: Vec<FileInfo> = serde_json::from_value(data["entries"].clone())?;
                    for file in &entries {
                        check_name(&file.name)?;
                    }
                    ensure!(
                        list.len() + entries.len() <= INBOX_LIMIT,
                        t!("error.transfer.inbox_large")
                    );
                    ensure!(
                        data["more"] != true || !entries.is_empty(),
                        t!("error.transfer.inbox_list")
                    );
                    list.extend(entries);
                    if data["more"] != true {
                        break;
                    }
                }
                return Ok(TransferEvent::Items(list));
            }
            Transfer::Upload(path) => {
                let source = Outgoing::local(&path, Kind::File)?;
                let name = source.offer.name.clone();
                let mut progress = Progress::new(name.clone(), true);
                self.send(source, |sent, total| {
                    if let Some(ev) = progress.step(sent, total) {
                        let _ = on_event(ev);
                    }
                })
                .await?;
                t!("transfer.sent", name = name)
            }
            Transfer::Download(name) => {
                check_name(&name)?;
                self.message(json!({"type":"get","name":name})).await?;
                let offer: Offer = serde_json::from_value(self.reply("send").await?)?;
                ensure!(
                    offer.kind == Kind::File && offer.name == name,
                    t!("error.transfer.mismatch")
                );
                let mut progress = Progress::new(offer.name.clone(), false);
                let (saved, _) = self
                    .receive(receiver, offer, |received, total| {
                        if let Some(ev) = progress.step(received, total) {
                            let _ = on_event(ev);
                        }
                    })
                    .await?;
                t!(
                    "transfer.saved_to",
                    path = receiver.inbox.path().join(saved).display()
                )
            }
            Transfer::Pull => {
                self.message(json!({"type":"pull"})).await?;
                loop {
                    let offer: Offer = serde_json::from_value(self.reply("send").await?)?;
                    ensure!(
                        offer.kind != Kind::File,
                        t!("error.transfer.clipboard_format")
                    );
                    let more = offer.more;
                    let mut progress = Progress::new(offer.name.clone(), false);
                    self.receive(receiver, offer, |received, total| {
                        if let Some(ev) = progress.step(received, total) {
                            let _ = on_event(ev);
                        }
                    })
                    .await?;
                    if !more {
                        break;
                    }
                }
                t!("transfer.copied_here")
            }
            Transfer::Push | Transfer::Paste(_) => {
                let paste = if let Transfer::Paste(id) = cmd {
                    Some(id)
                } else {
                    None
                };
                return self
                    .push(receiver.clipboard.read().await?, paste, on_event)
                    .await;
            }
            #[cfg(target_os = "linux")]
            Transfer::Selection { fd, kind, paste } => {
                return self
                    .push(Clipboard::receive(kind, fd).await?, paste, on_event)
                    .await;
            }
        };
        Ok(TransferEvent::Complete(result.into()))
    }

    async fn push(
        &mut self,
        sources: Vec<Outgoing>,
        paste: Option<u64>,
        on_event: &mut impl FnMut(TransferEvent) -> bool,
    ) -> Result<TransferEvent> {
        for source in sources {
            let mut progress = Progress::new(source.offer.name.clone(), true);
            self.send(source, |sent, total| {
                if let Some(ev) = progress.step(sent, total) {
                    let _ = on_event(ev);
                }
            })
            .await?;
        }
        Ok(match paste {
            Some(id) => TransferEvent::ClipboardReady(id),
            None => TransferEvent::Complete(t!("transfer.copied_there").into()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_throttles_sub_percent_chunks_until_one_megabyte_or_completion() {
        let total = 500 * 1024 * 1024;
        let mut progress = Progress::new("archive.tar", true);

        let Some(TransferEvent::Progress {
            name,
            transferred,
            total: reported_total,
            upload,
        }) = progress.step(16 * 1024, total)
        else {
            panic!("expected initial chunk progress");
        };
        assert_eq!(name, "archive.tar");
        assert_eq!(transferred, 16 * 1024);
        assert_eq!(reported_total, total);
        assert!(upload);

        assert!(progress.step(512 * 1024, total).is_none());
        let Some(TransferEvent::Progress { transferred, .. }) = progress.step(1040 * 1024, total)
        else {
            panic!("expected 1 MiB step progress within same percent bucket");
        };
        assert_eq!(transferred, 1040 * 1024);

        let Some(TransferEvent::Progress { transferred, .. }) = progress.step(total, total) else {
            panic!("expected final completion progress");
        };
        assert_eq!(transferred, total);
    }
}
