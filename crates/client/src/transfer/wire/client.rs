use super::{Cancelled, Receiver, Wire};
use crate::transfer::*;
use serde_json::{Value, json};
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
        self.watched = self.watch().await.unwrap_or(false);
        loop {
            if let Some(news) = self.news.take() {
                if !on_event(TransferEvent::RemoteCopied) {
                    break;
                }
                // Even if it stays there, it is newer than what was here at the last look.
                receiver.seen = self.here;
                // Nobody asked for the contents, so nobody has to know if they do not arrive.
                if let Err(err) = self.follow(&mut receiver, news).await {
                    self.give_up(&mut receiver, &err).await;
                }
                continue;
            }
            let cmd = tokio::select! {
                cmd = commands.recv() => cmd,
                packet = self.channel.recv(), if self.watched => {
                    match packet {
                        Some(packet) => _ = self.is_news(&packet),
                        // The next command reports the loss.
                        None => self.watched = false,
                    }
                    continue;
                }
            };
            let Some(cmd) = cmd else { break };
            let cause = match &cmd {
                Transfer::Push(cause) => Some(*cause),
                #[cfg(target_os = "linux")]
                Transfer::Selection { cause, .. } => Some(*cause),
                _ => None,
            };
            let event = match self.run(&mut receiver, cmd, &mut on_event).await {
                Ok(event) => event,
                Err(err) => {
                    if !self.channel.is_open() {
                        return Err(err);
                    }
                    self.give_up(&mut receiver, &err).await;
                    (cause != Some(Cause::Return)).then(|| TransferEvent::Error(err.to_string()))
                }
            };
            if let Some(event) = event
                && !on_event(event)
            {
                break;
            }
        }
        Ok(())
    }

    /// Asks the host to tell about its clipboard. Older ones refuse.
    async fn watch(&mut self) -> Result<bool> {
        self.message(json!({"type":"watch"})).await?;
        // There is no limit, because the connection may not even be there yet.
        let answer = self.channel.recv().await;
        let answer = answer.context(t!("error.transfer.channel_lost"))?;
        Ok(serde_json::from_slice::<Value>(&answer.data)?["type"] == "watching")
    }

    async fn give_up(&mut self, receiver: &mut Receiver, err: &anyhow::Error) {
        receiver.batch.clear();
        if !err.is::<Cancelled>() {
            let _ = self.message(json!({"type":"error"})).await;
        }
    }

    /// Brings here what was copied there.
    async fn follow(&mut self, receiver: &mut Receiver, news: Value) -> Result<()> {
        if !receiver.clipboard.is_quiet() {
            return Ok(());
        }
        receiver.before = receiver.mark().await;
        if news["size"].as_u64().is_none_or(|size| size > PNG_MAX) {
            return Ok(());
        }
        // Files that nobody saved stay out of the inbox, and go with the next contents.
        let mut place = tempfile::Builder::new();
        place.prefix("raydesk-");
        // Other users do not even get to see the names.
        #[cfg(unix)]
        place.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
        let place = place.tempdir()?;
        let inbox = std::mem::replace(&mut receiver.inbox, Inbox::new(place.path()));
        let fetched = self.pull(receiver, &mut |_| true, true).await;
        receiver.inbox = inbox;
        fetched?;
        self.here = receiver.seen;
        receiver.copied = Some(place);
        Ok(())
    }

    async fn run(
        &mut self,
        receiver: &mut Receiver,
        cmd: Transfer,
        on_event: &mut impl FnMut(TransferEvent) -> bool,
    ) -> Result<Option<TransferEvent>> {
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
                return Ok(Some(TransferEvent::Items(list)));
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
                self.pull(receiver, on_event, false).await?;
                t!("transfer.copied_here")
            }
            Transfer::Push(cause) => {
                let unasked = cause == Cause::Return;
                if unasked && !receiver.clipboard.is_quiet() {
                    return Ok(None);
                }
                let copied = receiver.clipboard.read().await?;
                let copied = copied.filter(|copied| !(unasked && copied.secret));
                let contents = copied.map(|copied| copied.contents);
                return self.push(receiver, contents, cause, on_event).await;
            }
            #[cfg(target_os = "linux")]
            Transfer::Selection { fd, kind, cause } => {
                let contents = Clipboard::receive(kind, fd).await?;
                return self.push(receiver, Some(contents), cause, on_event).await;
            }
        };
        Ok(Some(TransferEvent::Complete(result.into())))
    }

    async fn pull(
        &mut self,
        receiver: &mut Receiver,
        on_event: &mut impl FnMut(TransferEvent) -> bool,
        unasked: bool,
    ) -> Result<()> {
        self.message(json!({"type":"pull"})).await?;
        loop {
            let mut offer: Offer = serde_json::from_value(self.reply("send").await?)?;
            offer.unasked = unasked;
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
                return Ok(());
            }
        }
    }

    async fn push(
        &mut self,
        receiver: &mut Receiver,
        contents: Option<Contents>,
        cause: Cause,
        on_event: &mut impl FnMut(TransferEvent) -> bool,
    ) -> Result<Option<TransferEvent>> {
        let mark = contents.as_ref().map(Contents::mark);
        let is_there = self.watched && (mark.is_none() || mark == receiver.seen);
        self.here = mark;
        match cause {
            Cause::Paste(id) if is_there => return Ok(Some(TransferEvent::ClipboardReady(id))),
            // Files go with a paste only, because each time leaves a copy in the inbox there.
            Cause::Return
                if is_there || !self.watched || matches!(contents, Some(Contents::Files(_))) =>
            {
                return Ok(None);
            }
            _ => {}
        }
        for mut source in contents.context(t!("error.clipboard.nothing"))?.offers()? {
            source.offer.unasked = cause == Cause::Return;
            let mut progress = Progress::new(source.offer.name.clone(), true);
            self.send(source, |sent, total| {
                if cause != Cause::Return
                    && let Some(ev) = progress.step(sent, total)
                {
                    let _ = on_event(ev);
                }
            })
            .await?;
        }
        receiver.seen = mark;
        Ok(match cause {
            Cause::Paste(id) => Some(TransferEvent::ClipboardReady(id)),
            Cause::Menu => Some(TransferEvent::Complete(t!("transfer.copied_there").into())),
            Cause::Return => None,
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
