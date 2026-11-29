using System;
using System.Collections.Generic;
using System.Linq;
using MusicBeePlugin.Providers;
using MusicBeePlugin.Models;
using MusicBeePlugin.Settings;
using MusicBeePlugin.Ffi.Generated;
using MusicBeePlugin.Utilities;

namespace MusicBeePlugin.Ffi
{
    /// <summary>
    ///     The read side of the FFI RPC: maps a Rust <c>query_data</c> request
    ///     (a <see cref="QueryType"/> id + MessagePack params) to a provider call
    ///     and builds the canonical DTO reply. FFI-free (works with byte[]), so it
    ///     unit-tests against mock providers with no P/Invoke. The caller
    ///     (<see cref="NativeBridge"/>) serializes the kinds <see cref="SerialHostCalls"/> names.
    /// </summary>
    internal sealed class QueryHandlers
    {
        private readonly IPlayerDataProvider _player;
        private readonly ITrackDataProvider _track;
        private readonly IPlaylistDataProvider _playlist;
        private readonly ILibraryDataProvider _library;
        private readonly IPodcastDataProvider _podcast;
        private readonly IUserSettings _userSettings;

        public QueryHandlers(
            IPlayerDataProvider player,
            ITrackDataProvider track,
            IPlaylistDataProvider playlist,
            ILibraryDataProvider library,
            IPodcastDataProvider podcast,
            IUserSettings userSettings)
        {
            _player = player;
            _track = track;
            _playlist = playlist;
            _library = library;
            _podcast = podcast;
            _userSettings = userSettings;
        }

        /// <summary>
        ///     Serve a query. Returns the result to pack once the call is out of
        ///     MusicBee, or null if the query type is unknown.
        /// </summary>
        public QueryReply Handle(int queryType, byte[] p)
        {
            switch ((QueryType)queryType)
            {
                case QueryType.PlayerState: return Reply(BuildPlayerState());
                case QueryType.TrackInfo: return Reply(BuildTrackInfo());
                case QueryType.CoverData: return Reply(BuildCover());
                case QueryType.Lyrics: return Reply(BuildLyrics());
                case QueryType.NowPlayingLyricsSynced: return Reply(BuildSyncedLyrics());
                case QueryType.HasLastFmAccount: return Reply(_player.HasLastFmAccount());
                case QueryType.NowPlayingDetails: return Reply(BuildTrackDetails());
                case QueryType.PlaybackPosition: return Reply(BuildPlaybackPosition());
                case QueryType.OutputDevices: return Reply(BuildOutputDevices());
                case QueryType.NowPlayingRating: return Reply(_track.GetNowPlayingRating() ?? string.Empty);
                case QueryType.NowPlayingLfmRating: return Reply(_track.GetNowPlayingLastfmStatus().ToString());
                case QueryType.PluginVersion: return Reply(_userSettings.CurrentVersion ?? string.Empty);
                case QueryType.PlaylistList: return Reply(BuildPlaylists(Page(p)));
                case QueryType.PlaylistTracks: return Reply(_playlist.GetPlaylistFiles(Q(p).query));
                case QueryType.PlaylistCatalog: return Reply(BuildPlaylistCatalog(Page(p)));
                case QueryType.PlaylistCreate: return Reply(BuildCreatedPlaylist(Msgpack.Deserialize<PlaylistCreateParams>(p)));
                case QueryType.NowPlayingList: return Reply(BuildNowPlayingList(Page(p), ordered: false));
                case QueryType.NowPlayingListOrdered: return Reply(BuildNowPlayingList(Page(p), ordered: true));
                case QueryType.NowPlayingListPaths: return Reply(_track.GetNowPlayingListPaths());
                case QueryType.NowPlayingListOrder: return Reply(_track.GetNowPlayingListOrder());
                case QueryType.PodcastSubscriptions: return Reply(BuildSubscriptions(Page(p)));
                case QueryType.PodcastSubscription: return Reply(_podcast.GetSubscription(Q(p).query));
                case QueryType.PodcastEpisodes: return Reply(BuildEpisodes(Msgpack.Deserialize<PodcastEpisodesParams>(p)));
                case QueryType.PodcastEpisode: return Reply(BuildEpisode(Msgpack.Deserialize<PodcastEpisodeParams>(p)));
                case QueryType.PodcastArtwork: return Reply(_podcast.GetSubscriptionArtwork(Q(p).query));
                case QueryType.RadioStations: return Reply(BuildRadioStations(Page(p)));
                case QueryType.LibraryBrowseGenres: return Reply(BuildBrowseGenres(Page(p)));
                case QueryType.LibraryBrowseArtists: return Reply(BuildBrowseArtists(Msgpack.Deserialize<BrowseParams>(p)));
                case QueryType.LibraryBrowseAlbums: return Reply(BuildBrowseAlbums(Page(p)));
                case QueryType.LibraryBrowseTracks: return Reply(BuildBrowseTracks(Page(p)));
                case QueryType.LibraryGenreArtists: return Reply(BuildGenreArtists(Q(p)));
                case QueryType.LibraryArtistAlbums: return Reply(BuildArtistAlbums(Q(p)));
                case QueryType.LibraryAlbumTracks: return Reply(BuildAlbumTracks(Q(p)));
                case QueryType.LibraryGenreTracks: return Reply(BuildGenreTracks(Q(p)));
                case QueryType.AlbumIdentifiers: return Reply(BuildAlbumIdentifiers());
                case QueryType.ArtworkRawForPath: return Reply(BuildArtworkRaw(Msgpack.Deserialize<PathParams>(p)));
                case QueryType.ArtworkLocationForPath: return Reply(BuildArtworkLocation(Msgpack.Deserialize<PathParams>(p)));
                case QueryType.BatchMetadata: return Reply(BuildBatchMetadata(Msgpack.Deserialize<BatchMetadataParams>(p)));
                case QueryType.LibraryTrackPaths: return Reply(_library.GetAllTrackPaths());
                case QueryType.LibraryExcludedPaths: return Reply(_library.GetExcludedPaths());
                case QueryType.MediaPaths: return Reply(_library.GetSourcePaths((LibrarySource)Msgpack.Deserialize<SourceParams>(p).source));
                case QueryType.ArtistPictureThumb: return Reply(_library.GetArtistPictureThumb(Q(p).query));
                case QueryType.LibraryTracksForPaths: return Reply(_library.GetTracksForPaths(Msgpack.Deserialize<PathsParams>(p).paths));
                case QueryType.LibraryTrackTags: return Reply(_library.GetTrackTags(Msgpack.Deserialize<PathsParams>(p).paths));
                case QueryType.TagFieldNames: return Reply(_library.GetFieldNames(Msgpack.Deserialize<FieldsParams>(p).fields));
                case QueryType.TagsForPaths:
                    var tagsFor = Msgpack.Deserialize<TagsForPathsParams>(p);
                    return Reply(_library.GetTagsForPaths(tagsFor.fields, tagsFor.paths));
                case QueryType.NowPlayingTags: return Reply(_track.GetNowPlayingTags(Msgpack.Deserialize<FieldsParams>(p).fields));
                case QueryType.NowPlayingTagWrite:
                    var write = Msgpack.Deserialize<TagWriteParams>(p);
                    return Reply(_track.WriteNowPlayingTag(write.path, write.field, write.read_field, write.value));
                case QueryType.LibrarySyncDelta: return Reply(BuildSyncDelta(Msgpack.Deserialize<SyncDeltaParams>(p)));
                default: return null;
            }
        }

        private PlayerState BuildPlayerState() => new PlayerState
        {
            play_state = _player.GetPlayState().ToString(),
            volume = _player.GetVolume(),
            mute = _player.GetMute(),
            shuffle = _player.GetShuffleMode().ToString(),
            repeat = _player.GetRepeatMode().ToString(),
            position = _player.GetPosition(),
            scrobble = _player.GetScrobbleEnabled(),
            stop_after_current = _player.GetStopAfterCurrent(),
        };

        private TrackInfo BuildTrackInfo() => _track.GetNowPlayingTrackInfo() ?? new TrackInfo();

        /// <summary>
        ///     The now-playing artwork as MusicBee holds it: embedded art if
        ///     there is any, otherwise downloaded art. Status is 200 when
        ///     something was found and 404 when nothing was; the bytes are
        ///     unresized, because the core owns sizing and caching.
        /// </summary>
        private Cover BuildCover()
        {
            // A thin API read, matching the retired
            // CoverService.GetNowPlayingCover.
            var art = _track.GetNowPlayingArtwork();
            if (string.IsNullOrEmpty(art))
                art = _track.GetNowPlayingDownloadedArtwork();
            art = art ?? string.Empty;
            return new Cover { status = art.Length > 0 ? 200 : 404, cover = art };
        }

        private Lyrics BuildLyrics()
        {
            var text = _track.GetNowPlayingLyrics() ?? string.Empty;
            return new Lyrics { status = text.Length > 0 ? 200 : 404, lyrics = text };
        }

        private Lyrics BuildSyncedLyrics()
        {
            var text = _track.GetSyncedLyrics() ?? string.Empty;
            return new Lyrics { status = text.Length > 0 ? 200 : 404, lyrics = text };
        }

        private TrackDetails BuildTrackDetails() => _track.GetNowPlayingTrackDetails() ?? new TrackDetails();

        private PlaybackPositionResponse BuildPlaybackPosition() =>
            _track.GetPlaybackPosition() ?? new PlaybackPositionResponse();

        private OutputDevices BuildOutputDevices() => _player.GetOutputDevices() ?? new OutputDevices();

        private Page<Playlist> BuildPlaylists(PaginationParams p) =>
            Paginate(_playlist.GetPlaylists(), p.offset, p.limit);

        private Page<PlaylistEntry> BuildPlaylistCatalog(PaginationParams p) =>
            Paginate(_playlist.GetPlaylistCatalog(), p.offset, p.limit);

        /// <summary>A write answered as a query, because the caller needs the new url back.</summary>
        private string BuildCreatedPlaylist(PlaylistCreateParams p)
        {
            if (string.IsNullOrWhiteSpace(p.name)) return string.Empty;
            var files = (p.files ?? new List<string>()).ToArray();
            return _playlist.CreatePlaylist(p.folder, p.name, files);
        }

        /// <summary>
        ///     A page of the now-playing list. <paramref name="ordered" /> picks
        ///     the variant: the "ordered" walk runs from the current track
        ///     forward and reports the length of that walk as its total, while
        ///     the sequential one pages the whole queue and reports the real
        ///     count. The two totals mean different things - see below.
        /// </summary>
        private Page<NowPlayingListTrack> BuildNowPlayingList(PaginationParams p, bool ordered)
        {
            // Platform never crosses the FFI: the core asks for "ordered" (iOS,
            // anchored at the current track) or the sequential page (Android).
            // Tags are read only for the requested window, and the list is live,
            // so it is never cached.
            var data = (ordered
                ? _track.GetNowPlayingListOrdered(p.offset, p.limit)
                : _track.GetNowPlayingListPage(p.offset, p.limit)).ToList();
            // The ordered walk stops at the end of the queue (or shuffle cycle), so its total is the
            // walk's length, not the full-queue count. Reporting the latter ships
            // total=N beside fewer than N items, and an iOS client sizing its list
            // off total then indexes past the end.
            return new Page<NowPlayingListTrack>
            {
                offset = p.offset,
                limit = p.limit,
                total = ordered ? data.Count : _track.GetNowPlayingListCount(),
                data = data,
            };
        }

        private Page<PodcastSubscription> BuildSubscriptions(PaginationParams p) =>
            _podcast.GetSubscriptions(p.offset, p.limit);

        private Page<PodcastEpisode> BuildEpisodes(PodcastEpisodesParams p) =>
            _podcast.GetEpisodes(p.id, p.offset, p.limit);

        private List<PodcastEpisode> BuildEpisode(PodcastEpisodeParams p) =>
            _podcast.GetEpisode(p.id, p.index);

        private Page<RadioStation> BuildRadioStations(PaginationParams p) =>
            Paginate(_library.GetRadioStations(0, FetchAll), p.offset, p.limit);

        private Page<GenreData> BuildBrowseGenres(PaginationParams p) =>
            Paginate(_library.BrowseGenres(0, FetchAll), p.offset, p.limit);

        private Page<ArtistData> BuildBrowseArtists(BrowseParams p) =>
            Paginate(_library.BrowseArtists(0, FetchAll, p.album_artists), p.offset, p.limit);

        private Page<AlbumData> BuildBrowseAlbums(PaginationParams p) =>
            Paginate(_library.BrowseAlbums(0, FetchAll), p.offset, p.limit);

        private Page<Track> BuildBrowseTracks(PaginationParams p) =>
            Paginate(_library.BrowseTracks(0, FetchAll), p.offset, p.limit);

        private List<ArtistData> BuildGenreArtists(QueryParams p) =>
            (_library.GetGenreArtists(p.query ?? string.Empty) ?? Enumerable.Empty<ArtistData>()).ToList();

        private List<AlbumData> BuildArtistAlbums(QueryParams p) =>
            _library.GetArtistAlbums(p.query ?? string.Empty) ?? new List<AlbumData>();

        private List<Track> BuildAlbumTracks(QueryParams p) =>
            (_library.GetAlbumTracks(p.query ?? string.Empty) ?? Enumerable.Empty<Track>()).ToList();

        private List<Track> BuildGenreTracks(QueryParams p) =>
            (_library.GetGenreTracks(p.query ?? string.Empty) ?? Enumerable.Empty<Track>()).ToList();

        // Cover-cache leaf providers: the host supplies raw ingredients, the Rust
        // core owns resize/hash/cache/serve. See ILibraryDataProvider for why the
        // single-pass GetAlbumIdentities replaces the old three-scan preparation.
        private List<AlbumIdentifier> BuildAlbumIdentifiers() =>
            _library.GetAlbumIdentities()
                .Select(a => new AlbumIdentifier
                {
                    artist = a.Artist ?? string.Empty,
                    album = a.Album ?? string.Empty,
                    path = a.Path ?? string.Empty,
                    modified = a.Modified,
                }).ToList();

        /// <summary>
        ///     The image bytes as MusicBee holds them, sent as MessagePack <c>bin</c>:
        ///     a base64 string would cost the cover build three more large copies
        ///     per album on the large-object heap.
        /// </summary>
        private byte[] BuildArtworkRaw(PathParams p)
        {
            return _library.GetArtworkDataForTrack(p.path ?? string.Empty) ?? Array.Empty<byte>();
        }

        /// <summary>
        ///     Where MusicBee keeps a track's artwork, without reading it, so the core
        ///     can read the picture itself off MusicBee's thread.
        /// </summary>
        private ArtworkLocation BuildArtworkLocation(PathParams p)
        {
            return _library.GetArtworkLocationForTrack(p.path ?? string.Empty);
        }

        private List<TrackMetadata> BuildBatchMetadata(BatchMetadataParams p) =>
            _library.GetBatchTrackMetadata(p.paths ?? Enumerable.Empty<string>())
                .Select(kv => new TrackMetadata
                {
                    path = kv.Key,
                    artist = kv.Value.Artist ?? string.Empty,
                    album = kv.Value.Album ?? string.Empty,
                }).ToList();

        private SyncDelta BuildSyncDelta(SyncDeltaParams p)
        {
            var (added, updated, deleted) = _library.GetSyncDelta(p.updated_since);
            return new SyncDelta { added = added, updated = updated, deleted = deleted };
        }

        private static QueryReply Reply<T>(T value) => QueryReply.Of(value);
        private static PaginationParams Page(byte[] p) => Msgpack.Deserialize<PaginationParams>(p);
        private static QueryParams Q(byte[] p) => Msgpack.Deserialize<QueryParams>(p);

        /// <summary>
        ///     Pass to a provider's (offset, limit) to request the entire
        ///     collection. MusicBee's lookup/list APIs can't page at the source,
        ///     so we fetch all and slice here (matching the shipped plugin).
        /// </summary>
        private const int FetchAll = int.MaxValue;

        /// <summary>
        ///     Materialize the full result, slice to the requested page, and
        ///     report the true total. This is the shipped PagedResponseHelper
        ///     semantics: <c>total</c> is the full count, not an
        ///     <c>offset + pageCount</c> approximation (which broke paging past
        ///     the first page). <c>limit &lt;= 0</c> means "the rest from offset".
        ///     Providers now yield the DTO directly, so there is no per-item map.
        /// </summary>
        private static Page<T> Paginate<T>(IEnumerable<T> source, int offset, int limit)
        {
            var all = (source ?? Enumerable.Empty<T>()).ToList();
            var take = limit > 0 ? limit : all.Count;
            var data = all.Skip(offset).Take(take).ToList();
            return new Page<T> { offset = offset, limit = limit, total = all.Count, data = data };
        }
    }
}
