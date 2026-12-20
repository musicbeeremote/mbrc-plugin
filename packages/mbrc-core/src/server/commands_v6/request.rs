use serde_json::Value;

use super::spelling::V6Name;
use super::{
    Ctx, Empty, OpResult, V6Error, dispatch_domain, library, media, opt_str, podcast,
    refuse_guarded_paths, reply, req_i64, req_str, req_str_array,
};
use crate::media::MediaSource;
use crate::protocol::messages::QueueType;
use crate::server::permissions::{Action, v6};

pub(crate) struct Request<'a> {
    data: &'a Value,
    command: Command<'a>,
}

enum Command<'a> {
    Tracks {
        mode: QueueType,
        srcs: Vec<String>,
        play: &'a str,
    },
    Folder(super::folders::FolderQueue<'a>),
    Library(library::QueueRequest<'a>),
    Media(MediaSource, library::QueueRequest<'a>),
    Episode {
        mode: QueueType,
        id: &'a str,
        index: i64,
    },
    Other(&'a str),
}

pub(super) fn queue_mode(data: &Value) -> Result<QueueType, V6Error> {
    QueueType::from_v6(req_str(data, "mode")?).map_err(|mut error| {
        error.field = Some("mode".into());
        error
    })
}

impl<'a> Request<'a> {
    pub(crate) fn parse(op: &'a str, data: &'a Value) -> Result<Self, V6Error> {
        let command = match op {
            "now_playing_queue" => Command::Tracks {
                mode: queue_mode(data)?,
                srcs: req_str_array(data, "srcs")?,
                play: opt_str(data, "play")?.unwrap_or(""),
            },
            "library_queue" => Command::Library(library::QueueRequest::parse(data)?),
            "library_folder_queue" => Command::Folder(super::folders::FolderQueue::parse(data)?),
            "media_queue" => {
                let request = library::QueueRequest::parse(data)?;
                Command::Media(media::source(data)?, request)
            }
            "podcast_episode_play" => Command::Episode {
                mode: queue_mode(data)?,
                id: req_str(data, "id")?,
                index: req_i64(data, "index")?,
            },
            _ => Command::Other(op),
        };
        Ok(Self { data, command })
    }

    pub(crate) fn action(&self) -> Option<Action> {
        Some(match &self.command {
            Command::Tracks { mode, srcs, .. } => Action::queue(*mode, Some(srcs.len())),
            Command::Folder(request) => Action::queue(request.placement.mode, None),
            Command::Library(request) | Command::Media(_, request) => {
                Action::queue(request.mode, None)
            }
            Command::Episode { mode, .. } => Action::queue(*mode, Some(1)),
            Command::Other(op) => return v6::action(op),
        })
    }

    pub(crate) fn dispatch(self, ctx: &Ctx) -> Option<OpResult> {
        let p = ctx.providers;
        if let Err(error) = refuse_guarded_paths(self.data, p, ctx.metadata_cache) {
            return Some(Err(error));
        }
        self.execute(ctx)
    }

    pub(super) fn execute(self, ctx: &Ctx) -> Option<OpResult> {
        let p = ctx.providers;
        Some(match self.command {
            Command::Tracks { mode, srcs, play } => ctx
                .edit_queue(|| p.queue(mode, srcs, play))
                .and_then(|_| reply(&Empty {})),
            Command::Library(request) => library::queue(self.data, request, ctx),
            Command::Folder(request) => request.execute(ctx),
            Command::Media(source, request) => media::queue(self.data, source, request, ctx),
            Command::Episode { mode, id, index } => podcast::episode_play(id, index, mode, ctx),
            Command::Other(op) => return dispatch_domain(op, self.data, ctx),
        })
    }
}
