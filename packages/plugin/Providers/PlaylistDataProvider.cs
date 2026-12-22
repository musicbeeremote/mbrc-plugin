using System;
using System.Collections.Generic;
using System.Linq;
using MusicBeePlugin.Providers;
using MusicBeePlugin.Models;
using MusicBeePlugin.Ffi;
using MusicBeePlugin.Ffi.Generated;
using MusicBeePlugin.Utilities;

namespace MusicBeePlugin.Providers
{
    /// <summary>
    ///     Data provider implementation for playlist and queue operations.
    ///     Contains all MusicBee-specific API logic including queue management and playlist operations.
    /// </summary>
    public class PlaylistDataProvider : IPlaylistDataProvider
    {
        private readonly Plugin.MusicBeeApiInterface _api;

        public PlaylistDataProvider(Plugin.MusicBeeApiInterface api)
        {
            _api = api;
        }

        #region Now Playing List Management

        public bool MoveNowPlayingTrack(int fromIndex, int toIndex)
        {
            // Create array for source indices (MusicBee API expects array)
            int[] fromIndices = { fromIndex };

            // Calculate destination index based on direction of move
            // This matches the logic from the original Plugin.RequestNowPlayingMove
            int destinationIndex;
            if (fromIndex > toIndex)
                destinationIndex = toIndex - 1;
            else
                destinationIndex = toIndex;

            // Call MusicBee API to move the track
            return _api.NowPlayingList_MoveFiles(fromIndices, destinationIndex);
        }

        public bool RemoveFromNowPlayingList(int index)
        {
            return _api.NowPlayingList_RemoveAt(index);
        }

        public bool ClearNowPlayingList()
        {
            return _api.NowPlayingList_Clear();
        }

        public bool PlayNowPlayingTrack(string fileUrl)
        {
            return _api.NowPlayingList_PlayNow(fileUrl);
        }

        public bool PlayNowPlayingByIndex(int index)
        {
            _api.NowPlayingList_QueryFiles(null);
            var trackToPlay = _api.NowPlayingList_GetListFileUrl(index);
            if (!string.IsNullOrEmpty(trackToPlay))
                return _api.NowPlayingList_PlayNow(trackToPlay);
            return false;
        }

        #endregion

        #region Queue Operations

        private static CommandOutcome BatchResult(bool accepted, int count) =>
            accepted ? CommandOutcome.Applied : count > 1 ? CommandOutcome.QueueUncertain : CommandOutcome.Refused;

        public CommandOutcome QueueFiles(QueuePlan plan)
        {
            var fileUrls = plan.Files.ToArray();
            switch (plan.Placement)
            {
                case QueueType.Next:
                    return BatchResult(_api.NowPlayingList_QueueFilesNext(fileUrls), fileUrls.Length);
                case QueueType.Last:
                    return BatchResult(_api.NowPlayingList_QueueFilesLast(fileUrls), fileUrls.Length);
                case QueueType.PlayNow:
                case QueueType.AddAndPlay:
                    if (!_api.NowPlayingList_Clear())
                        return CommandOutcome.Refused;
                    if (!_api.NowPlayingList_QueueFilesLast(fileUrls))
                        return CommandOutcome.QueueUncertain;
                    return _api.NowPlayingList_PlayNow(plan.Start)
                        ? CommandOutcome.Applied
                        : CommandOutcome.QueueUncertain;
                default:
                    return CommandOutcome.Refused;
            }
        }

        public CommandOutcome PlayAllLibrary(bool shuffle = false)
        {
            if (!_api.Library_QueryFilesEx(XmlFilterHelper.AllOf(LibrarySource.Library), out var songs) || !QueuePlan.HasSources(songs))
                return CommandOutcome.Refused;
            if (shuffle)
                return _api.NowPlayingList_PlayLibraryShuffled() ? CommandOutcome.Applied : CommandOutcome.QueueUncertain;

            var autoDj = _api.Player_GetAutoDjEnabled();
            if (autoDj && !_api.Player_EndAutoDj())
                return CommandOutcome.QueueUncertain;
            var shuffled = _api.Player_GetShuffle();
            if (shuffled && !_api.Player_SetShuffle(false))
                return CommandOutcome.QueueUncertain;
            if (!_api.NowPlayingList_Clear())
                return autoDj || shuffled ? CommandOutcome.QueueUncertain : CommandOutcome.Refused;
            if (!_api.NowPlayingList_QueueFilesNext(songs))
                return CommandOutcome.QueueUncertain;
            return _api.Player_PlayNextTrack() ? CommandOutcome.Applied : CommandOutcome.QueueUncertain;
        }

        #endregion

        #region Playlist Management

        public CommandOutcome PlayPlaylist(string playlistUrl)
        {
            if (string.IsNullOrWhiteSpace(playlistUrl)
                || !_api.Playlist_QueryFilesEx(playlistUrl, out var files)
                || !QueuePlan.HasSources(files))
                return CommandOutcome.Refused;

            return _api.Playlist_PlayNow(playlistUrl) ? CommandOutcome.Applied : CommandOutcome.QueueUncertain;
        }

        /// <summary>
        ///     One playlist's files, in playlist order. <c>Playlist_QueryFilesEx</c>
        ///     answers the whole playlist in a single call, so the core reads tags
        ///     for the page it serves rather than for every file here.
        /// </summary>
        public PlaylistFiles GetPlaylistFiles(string playlistUrl)
        {
            var format = _api.Playlist_GetType(playlistUrl);
            var files = Array.Empty<string>();
            if (format != Plugin.PlaylistFormat.Unknown &&
                (!_api.Playlist_QueryFilesEx(playlistUrl, out files) || files == null))
                throw new InvalidOperationException(nameof(_api.Playlist_QueryFilesEx));
            return new PlaylistFiles
            {
                name = _api.Playlist_GetName(playlistUrl) ?? string.Empty,
                paths = ReadPaths(files),
                kind = format.ToString()
            };
        }

        public IEnumerable<PlaylistEntry> GetPlaylistCatalog()
        {
            _api.Playlist_QueryPlaylists();

            while (true)
            {
                var url = _api.Playlist_QueryGetNextPlaylist();
                if (string.IsNullOrEmpty(url))
                    yield break;

                yield return new PlaylistEntry
                {
                    name = _api.Playlist_GetName(url) ?? string.Empty,
                    url = url,
                    kind = _api.Playlist_GetType(url).ToString()
                };
            }
        }

        public string CreatePlaylist(string folder, string name, string[] files)
        {
            if (files == null || !files.All(ValidPath)) return string.Empty;
            return _api.Playlist_CreatePlaylist(folder ?? string.Empty, name, files) ?? string.Empty;
        }

        private static List<string> ReadPaths(string[] files) => files.Select(path => path ?? string.Empty).ToList();

        private static bool IsExistingEntry(PlaylistFilesParams change, string path) =>
            change.expected_paths != null && change.expected_paths.Contains(path);

        private static bool ValidPath(string path) => !string.IsNullOrWhiteSpace(path) && path.IndexOf('\0') < 0;

        public CommandOutcome ApplyPlaylistChange(CommandType operation, PlaylistFilesParams change)
        {
            if (change == null || !ValidPath(change.url) ||
                change.files == null ||
                !change.files.All(path => ValidPath(path) || IsExistingEntry(change, path))) return CommandOutcome.Refused;
            var guarded = change.expected_kind != null && change.expected_paths != null;
            if (!guarded && (operation != CommandType.PlaylistDelete || change.expected_kind != null || change.expected_paths != null))
                return CommandOutcome.Refused;
            var url = change.url;
            var format = _api.Playlist_GetType(url);
            if (format == Plugin.PlaylistFormat.Unknown || !Enum.IsDefined(typeof(Plugin.PlaylistFormat), format) ||
                (guarded && format.ToString() != change.expected_kind)) return CommandOutcome.StalePlaylist;
            if (operation != CommandType.PlaylistDelete &&
                (format == Plugin.PlaylistFormat.Auto || format == Plugin.PlaylistFormat.Radio))
                return CommandOutcome.Refused;
            var files = change.files.ToArray();
            if (guarded)
            {
                if (!_api.Playlist_QueryFilesEx(url, out var current) || current == null) return CommandOutcome.Refused;
                if (!ReadPaths(current).SequenceEqual(change.expected_paths)) return CommandOutcome.StalePlaylist;
            }
            bool applied;
            switch (operation)
            {
                case CommandType.PlaylistDelete when files.Length == 0:
                    applied = _api.Playlist_DeletePlaylist(url);
                    break;
                case CommandType.PlaylistAppend when files.Length > 0:
                    applied = _api.Playlist_AppendFiles(url, files);
                    break;
                case CommandType.PlaylistSetFiles:
                    applied = _api.Playlist_SetFiles(url, files);
                    break;
                default:
                    return CommandOutcome.Refused;
            }

            return applied ? CommandOutcome.Applied : CommandOutcome.Refused;
        }

        public IEnumerable<Playlist> GetPlaylists()
        {
            _api.Playlist_QueryPlaylists();

            while (true)
            {
                var url = _api.Playlist_QueryGetNextPlaylist();
                if (string.IsNullOrEmpty(url))
                    yield break;

                var name = _api.Playlist_GetName(url);
                yield return new Playlist
                {
                    name = name ?? string.Empty,
                    url = url ?? string.Empty
                };
            }
        }

        #endregion
    }
}
