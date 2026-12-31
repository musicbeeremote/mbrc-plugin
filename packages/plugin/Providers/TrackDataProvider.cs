using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using MusicBeePlugin.Providers;
using MusicBeePlugin.Models;
using MusicBeePlugin.Ffi;
using MusicBeePlugin.Utilities;

namespace MusicBeePlugin.Providers
{
    /// <summary>
    ///     Data provider implementation for track and now-playing operations.
    ///     Contains all MusicBee-specific API logic including bulk tag retrieval and query operations.
    /// </summary>
    public class TrackDataProvider : ITrackDataProvider
    {
        private static readonly string[] SearchFields = { "ArtistPeople", "Title" };

        // The now-playing list item field set (read in one bulk Library_GetFileTags
        // per windowed track). The V4 wire codec drops album/album_artist for
        // Android; both carry the full set so V6+ can surface them (#329/#196).
        private static readonly Plugin.MetaDataType[] NowPlayingFields =
        {
            Plugin.MetaDataType.Artist, Plugin.MetaDataType.Album,
            Plugin.MetaDataType.AlbumArtist, Plugin.MetaDataType.TrackTitle,
        };

        private readonly Plugin.MusicBeeApiInterface _api;

        public TrackDataProvider(Plugin.MusicBeeApiInterface api)
        {
            _api = api;
        }

        #region Now Playing Track Info

        public string GetNowPlayingFileUrl()
        {
            return _api.NowPlaying_GetFileUrl();
        }

        public TrackInfo GetNowPlayingTrackInfo()
        {
            // Use bulk API to get basic track info efficiently
            var fields = new[]
            {
                Plugin.MetaDataType.Artist,
                Plugin.MetaDataType.TrackTitle,
                Plugin.MetaDataType.Album,
                Plugin.MetaDataType.Year,
                Plugin.MetaDataType.MultiArtist,
            };

            var results = new string[fields.Length];
            var path = GetNowPlayingFileUrl();
            var success = ReadPlayingTags(path, fields, out results);

            // Raw values only: the V4 empty-field fallbacks (Unknown Artist/Album,
            // title -> file name) live in the Rust V4 wire codec now.
            return new TrackInfo
            {
                artist = SafeGetResult(success, results, 0),
                title = SafeGetResult(success, results, 1),
                album = SafeGetResult(success, results, 2),
                year = SafeGetResult(success, results, 3),
                multi_artist = SafeGetResult(success, results, 4),
                path = path ?? string.Empty,
            };
        }

        /// <summary>The length of a local file in bytes, or -1 for a stream or a file that cannot be read.</summary>
        private static long FileLength(string path)
        {
            if (string.IsNullOrEmpty(path) || path.IndexOf("://", StringComparison.Ordinal) >= 0)
                return -1;
            try
            {
                return new System.IO.FileInfo(path).Length;
            }
            catch (Exception)
            {
                return -1;
            }
        }

        public TrackDetails GetNowPlayingTrackDetails()
        {
            // Use bulk API to get comprehensive track details efficiently
            var metadataFields = new[]
            {
                Plugin.MetaDataType.AlbumArtist,
                Plugin.MetaDataType.Genre,
                Plugin.MetaDataType.TrackNo,
                Plugin.MetaDataType.TrackCount,
                Plugin.MetaDataType.DiscNo,
                Plugin.MetaDataType.DiscCount,
                Plugin.MetaDataType.Grouping,
                Plugin.MetaDataType.Publisher,
                Plugin.MetaDataType.RatingAlbum,
                Plugin.MetaDataType.Composer,
                Plugin.MetaDataType.Comment,
                Plugin.MetaDataType.Encoder
            };

            var metadataResults = new string[metadataFields.Length];
            var path = GetNowPlayingFileUrl();
            var metadataSuccess = ReadPlayingTags(path, metadataFields, out metadataResults);

            // Raw values only; the empty-albumArtist -> "Unknown Artist" fallback
            // lives in the Rust V4 wire codec now.
            var details = new TrackDetails
            {
                albumArtist = string.Empty,
                genre = string.Empty,
                trackNo = string.Empty,
                trackCount = string.Empty,
                discNo = string.Empty,
                discCount = string.Empty,
                grouping = string.Empty,
                publisher = string.Empty,
                ratingAlbum = string.Empty,
                composer = string.Empty,
                comment = string.Empty,
                encoder = string.Empty,
            };

            if (metadataSuccess && metadataResults != null && metadataResults.Length >= metadataFields.Length)
            {
                details.albumArtist = metadataResults[0].Cleanup();
                details.genre = metadataResults[1].Cleanup();
                details.trackNo = metadataResults[2].Cleanup();
                details.trackCount = metadataResults[3].Cleanup();
                details.discNo = metadataResults[4].Cleanup();
                details.discCount = metadataResults[5].Cleanup();
                details.grouping = metadataResults[6].Cleanup();
                details.publisher = metadataResults[7].Cleanup();
                details.ratingAlbum = metadataResults[8].Cleanup();
                details.composer = metadataResults[9].Cleanup();
                details.comment = metadataResults[10].Cleanup();
                details.encoder = metadataResults[11].Cleanup();
            }

            // Get file properties (these use different API methods)
            details.kind = _api.NowPlaying_GetFileProperty(Plugin.FilePropertyType.Kind).Cleanup();
            details.format = _api.NowPlaying_GetFileProperty(Plugin.FilePropertyType.Format).Cleanup();
            details.size = _api.NowPlaying_GetFileProperty(Plugin.FilePropertyType.Size).Cleanup();
            details.channels = _api.NowPlaying_GetFileProperty(Plugin.FilePropertyType.Channels).Cleanup();
            details.sampleRate = _api.NowPlaying_GetFileProperty(Plugin.FilePropertyType.SampleRate).Cleanup();
            details.bitrate = _api.NowPlaying_GetFileProperty(Plugin.FilePropertyType.Bitrate).Cleanup();
            details.dateModified = _api.NowPlaying_GetFileProperty(Plugin.FilePropertyType.DateModified).Cleanup();
            details.dateAdded = _api.NowPlaying_GetFileProperty(Plugin.FilePropertyType.DateAdded).Cleanup();
            details.lastPlayed = _api.NowPlaying_GetFileProperty(Plugin.FilePropertyType.LastPlayed).Cleanup();
            details.playCount = _api.NowPlaying_GetFileProperty(Plugin.FilePropertyType.PlayCount).Cleanup();
            details.skipCount = _api.NowPlaying_GetFileProperty(Plugin.FilePropertyType.SkipCount).Cleanup();
            details.duration = _api.NowPlaying_GetFileProperty(Plugin.FilePropertyType.Duration).Cleanup();
            details.sizeBytes = FileLength(path);
            details.dateModifiedUtc = details.dateModified.ToIso8601Utc();
            details.lastPlayedUtc = details.lastPlayed.ToIso8601Utc();

            return details;
        }

        public PlaybackPositionResponse GetPlaybackPosition()
        {
            var current = _api.GetPlaybackPosition();
            var total = _api.NowPlaying_GetDuration();
            return new PlaybackPositionResponse { current = current, total = total };
        }

        #endregion

        #region Media Content

        public string GetNowPlayingArtwork()
        {
            return _api.NowPlaying_GetArtwork();
        }

        public string GetNowPlayingDownloadedArtwork()
        {
            return _api.ApiRevision >= 17 ? _api.NowPlaying_GetDownloadedArtwork() : string.Empty;
        }

        public string GetNowPlayingLyrics()
        {
            var lyrics = _api.NowPlaying_GetLyrics();

            if (!string.IsNullOrEmpty(lyrics))
                return lyrics;

            return _api.ApiRevision >= 17 ? _api.NowPlaying_GetDownloadedLyrics() : string.Empty;
        }

        public string GetSyncedLyrics()
        {
            // Prefer real synchronized (LRC) lyrics for the current file, then
            // unsynchronised, before the paramless now-playing lyrics - a track can
            // have synced LRC the paramless call does not return (#113).
            var url = _api.NowPlaying_GetFileUrl();
            if (!string.IsNullOrEmpty(url) && _api.Library_GetLyrics != null)
            {
                var synced = _api.Library_GetLyrics(url, Plugin.LyricsType.Synchronised);
                if (!string.IsNullOrEmpty(synced))
                    return synced;

                var unsynced = _api.Library_GetLyrics(url, Plugin.LyricsType.UnSynchronised);
                if (!string.IsNullOrEmpty(unsynced))
                    return unsynced;
            }

            return GetNowPlayingLyrics();
        }

        #endregion

        #region Now Playing List Operations

        /// <summary>
        ///     The first queued file whose artist or title contains the query, of
        ///     any kind: MusicBee ignores a filter's source on the now playing list.
        /// </summary>
        public string SearchNowPlayingList(string query)
        {
            var filter = XmlFilterHelper.CreateFilter(SearchFields, query, false);
            if (!_api.NowPlayingList_QueryFiles(filter))
                return string.Empty;

            while (true)
            {
                var currentTrack = _api.NowPlayingList_QueryGetNextFile();
                if (string.IsNullOrEmpty(currentTrack))
                    break;

                // Use bulk API for efficiency - get both artist and title in one call
                var fields = new[] { Plugin.MetaDataType.Artist, Plugin.MetaDataType.TrackTitle };
                var results = new string[2];
                var success = _api.Library_GetFileTags(currentTrack, fields, out results);

                if (!success || results.Length < 2)
                    continue;

                var artist = results[0] ?? string.Empty;
                var title = results[1] ?? string.Empty;

                if (title.IndexOf(query, StringComparison.OrdinalIgnoreCase) >= 0 ||
                    artist.IndexOf(query, StringComparison.OrdinalIgnoreCase) >= 0)
                    return currentTrack;
            }

            return null;
        }

        public IEnumerable<NowPlayingListTrack> GetNowPlayingListOrdered(int offset, int limit)
        {
            if (!_api.NowPlayingList_QueryFiles(null))
                yield break;

            // Tags are read ONLY inside the window [offset, offset+limit), so a
            // page costs O(limit) tag reads, not O(list).
            // Take before Skip: a window ending at or before 0 stays empty.
            var windowEnd = limit > 0 ? Math.Min((long)offset + limit, int.MaxValue) : int.MaxValue;
            foreach (var step in PlayOrder().Take((int)windowEnd).Skip(offset))
                yield return ReadTrack(step.Index, step.Path, step.Index);
        }

        /// <summary>A now-playing row with its tags read by storage index.</summary>
        /// <remarks>
        ///     By INDEX, not URL: every virtual track of a single-file .cue album reports
        ///     the container URL, whose tags are empty (#87). Values are raw; the V4
        ///     "Unknown Artist" and file-name title fallbacks live in the Rust wire codec.
        /// </remarks>
        private NowPlayingListTrack ReadTrack(int index, string path, int position)
        {
            var success = _api.NowPlayingList_GetFileTags(index, NowPlayingFields, out var results);
            return new NowPlayingListTrack
            {
                artist = SafeGetResult(success, results, 0),
                album = SafeGetResult(success, results, 1),
                album_artist = SafeGetResult(success, results, 2),
                title = SafeGetResult(success, results, 3),
                position = position,
                path = path
            };
        }

        public NowPlayingOrder GetNowPlayingListOrder()
        {
            var order = new NowPlayingOrder { positions = new List<int>(), paths = new List<string>() };
            if (!_api.NowPlayingList_QueryFiles(null))
                return order;

            foreach (var step in PlayOrder())
            {
                order.positions.Add(step.Index);
                order.paths.Add(step.Path);
            }

            return order;
        }

        /// <summary>The play order from the current track: each storage index once, with its path.</summary>
        /// <remarks>
        ///     With repeat all, <c>NowPlayingList_GetNextIndex</c> wraps around and never runs
        ///     out, so the walk stops at the first index it has already visited (#307). The
        ///     caller has already run <c>NowPlayingList_QueryFiles</c>.
        /// </remarks>
        private IEnumerable<(int Index, string Path)> PlayOrder()
        {
            var visited = new HashSet<int>();
            var itemIndex = _api.NowPlayingList_GetCurrentIndex();
            while (visited.Add(itemIndex))
            {
                var trackPath = _api.NowPlayingList_GetListFileUrl(itemIndex);
                if (string.IsNullOrEmpty(trackPath))
                    yield break;

                yield return (itemIndex, trackPath);
                itemIndex = _api.NowPlayingList_GetNextIndex(visited.Count);
            }
        }

        public IEnumerable<NowPlayingListTrack> GetNowPlayingListPage(int offset, int limit)
        {
            if (!_api.NowPlayingList_QueryFiles(null))
                yield break;

            // By INDEX rather than the query cursor, so a row's path and tags come
            // from the same index and cannot be attributed to different tracks.
            // That also lets the window be entered directly instead of pulling a
            // path per item to advance a cursor.
            var windowEnd = limit > 0 ? (long)offset + limit : long.MaxValue;
            var index = offset > 0 ? offset : 0;
            var position = index + 1;
            while (position <= windowEnd)
            {
                var trackPath = _api.NowPlayingList_GetListFileUrl(index);
                if (string.IsNullOrEmpty(trackPath))
                    break;

                yield return ReadTrack(index, trackPath, position);

                index++;
                position++;
            }
        }

        public int GetNowPlayingListCount()
        {
            return GetNowPlayingListPaths().Length;
        }

        public string[] GetNowPlayingListPaths()
        {
            // Paths-only enumeration: the whole list's URLs in one call, no tag
            // reads. What the page query cannot give, since it reads its window.
            return _api.NowPlayingList_QueryFilesEx(null, out var files) && files != null
                ? files
                : Array.Empty<string>();
        }

        #endregion

        #region Rating Operations

        public string GetNowPlayingRating()
        {
            var currentTrack = _api.NowPlaying_GetFileUrl();
            if (string.IsNullOrEmpty(currentTrack))
                return string.Empty;

            var rating = _api.Library_GetFileTag(currentTrack, Plugin.MetaDataType.Rating);

            // Convert decimal separator to dots for consistency
            var decimalSeparator = Convert.ToChar(CultureInfo.CurrentCulture.NumberFormat
                .NumberDecimalSeparator, CultureInfo.InvariantCulture);
            return rating.Replace(decimalSeparator, '.');
        }

        private bool IsPlayingSource(string path)
        {
            if (string.IsNullOrWhiteSpace(path) || !_api.NowPlayingList_QueryFiles(null))
                return false;

            var index = _api.NowPlayingList_GetCurrentIndex();
            return index >= 0
                && string.Equals(_api.NowPlayingList_GetListFileUrl(index), path, StringComparison.Ordinal)
                && string.Equals(GetNowPlayingFileUrl(), path, StringComparison.Ordinal);
        }

        public TagWriteResult WriteNowPlayingRating(string path, string value)
        {
            if (!IsPlayingSource(path))
                return TagWriteOutcome("stale_track", string.Empty);

            var stored = string.Empty;
            if (value != string.Empty)
            {
                if (!decimal.TryParse(value, NumberStyles.AllowDecimalPoint, CultureInfo.InvariantCulture, out var stars)
                    || stars < 0 || stars > 5 || stars % 0.5m != 0)
                    return TagWriteOutcome("failed", "Invalid rating");
                stored = stars.ToString(CultureInfo.CurrentCulture);
            }

            if (!_api.Library_SetFileTag(path, Plugin.MetaDataType.Rating, stored))
                return TagWriteOutcome("failed", "MusicBee declined the rating");
            if (!_api.Library_CommitTagsToFile(path))
                return TagWriteOutcome("failed", "MusicBee could not commit the rating");

            _api.Player_GetShowRatingTrack();
            _api.MB_RefreshPanels();
            var result = TagWriteOutcome("written", string.Empty);
            result.value = _api.Library_GetFileTag(path, Plugin.MetaDataType.Rating) ?? string.Empty;
            return result;
        }

        public bool SetNowPlayingRating(string rating)
        {
            var currentTrack = _api.NowPlaying_GetFileUrl();
            if (string.IsNullOrEmpty(currentTrack))
                return false;

            try
            {
                var decimalSeparator = Convert.ToChar(CultureInfo.CurrentCulture
                    .NumberFormat.NumberDecimalSeparator, CultureInfo.InvariantCulture);
                rating = rating.Replace('.', decimalSeparator);

                if (!float.TryParse(rating, out var fRating))
                    fRating = -1;

                // Only set rating if it's valid (0-5) or empty string
                if ((fRating >= 0 && fRating <= 5) || rating == "")
                {
                    var value = rating == ""
                        ? rating.ToString(CultureInfo.CurrentCulture)
                        : fRating.ToString(CultureInfo.CurrentCulture);

                    var success = _api.Library_SetFileTag(currentTrack, Plugin.MetaDataType.Rating, value);
                    if (!success) return false;

                    var commitSuccess = _api.Library_CommitTagsToFile(currentTrack);
                    _api.Player_GetShowRatingTrack(); // Returns void - refresh UI
                    _api.MB_RefreshPanels(); // Returns void - refresh UI
                    return commitSuccess;
                }

                return false;
            }
            catch
            {
                return false;
            }
        }

        #endregion

        #region Last.fm Operations

        public LastfmStatus GetNowPlayingLastfmStatus()
        {
            // Compared literal-first: the tag read is null whenever nothing is loaded,
            // which is the ordinary state at startup.
            return ParseLastfmStatus(_api.NowPlaying_GetFileTag(Plugin.MetaDataType.RatingLove));
        }

        private static LastfmStatus ParseLastfmStatus(string apiReply)
        {
            if ("L".Equals(apiReply, StringComparison.Ordinal) ||
                "lfm".Equals(apiReply, StringComparison.Ordinal) ||
                "Llfm".Equals(apiReply, StringComparison.Ordinal))
                return LastfmStatus.Love;
            if ("B".Equals(apiReply, StringComparison.Ordinal) ||
                "Blfm".Equals(apiReply, StringComparison.Ordinal))
                return LastfmStatus.Ban;
            return LastfmStatus.Normal;
        }

        public bool SetNowPlayingLastfmStatus(LastfmStatus status)
        {
            return SetLastfmStatus(_api.NowPlaying_GetFileUrl(), status);
        }

        public TagWriteResult WriteNowPlayingLastfm(string path, LastfmStatus status)
        {
            if (!IsPlayingSource(path))
                return TagWriteOutcome("stale_track", string.Empty);
            if (!SetLastfmStatus(path, status))
                return TagWriteOutcome("failed", "MusicBee declined the Last.fm status");

            var result = TagWriteOutcome("written", string.Empty);
            result.value = ParseLastfmStatus(_api.Library_GetFileTag(path, Plugin.MetaDataType.RatingLove)).ToString();
            return result;
        }

        private bool SetLastfmStatus(string fileUrl, LastfmStatus status)
        {
            string tagValue;

            switch (status)
            {
                case LastfmStatus.Love:
                    tagValue = "Llfm";
                    break;
                case LastfmStatus.Ban:
                    tagValue = "Blfm";
                    break;
                case LastfmStatus.Normal:
                    tagValue = "lfm";
                    break;
                default:
                    return false;
            }

            return _api.Library_SetFileTag(fileUrl, Plugin.MetaDataType.RatingLove, tagValue);
        }

        #endregion

        #region Tag Operations

        public bool SetTrackTag(string fileUrl, int field, string value)
        {
            return _api.Library_SetFileTag(fileUrl, (Plugin.MetaDataType)field, value);
        }

        public bool CommitTrackTags(string fileUrl)
        {
            return _api.Library_CommitTagsToFile(fileUrl);
        }

        public PathTags GetNowPlayingTags(List<int> fields)
        {
            var path = GetNowPlayingFileUrl() ?? string.Empty;
            if (path.Length == 0)
                return new PathTags { path = string.Empty, values = new List<string>() };

            var types = ToMetaDataTypes(fields);
            var success = ReadPlayingTags(path, types, out var results);
            var values = new List<string>(types.Length);
            for (var i = 0; i < types.Length; i++)
                values.Add(SafeGetResult(success, results, i));
            return new PathTags { path = path, values = values };
        }

        private string ReadEditedTag(string path, Plugin.MetaDataType field)
        {
            var value = _api.Library_GetFileTag(path, field) ?? string.Empty;
            return field == Plugin.MetaDataType.Genre
                ? _api.Library_GetFileTag(path, Plugin.MetaDataType.Genres).PreferredGenres(value)
                : value;
        }

        /// <summary>Sets one field of the playing file, if it is still <paramref name="path" />.</summary>
        /// <remarks>
        ///     <paramref name="readField" /> is read before and after: MusicBee answers a
        ///     write it will not keep with success, and only the two reads tell. Its panels
        ///     keep showing the old value until refreshed, so a committed write refreshes them.
        /// </remarks>
        public TagWriteResult WriteNowPlayingTag(string path, int field, int readField, string value)
        {
            var playing = GetNowPlayingFileUrl() ?? string.Empty;
            if (string.IsNullOrEmpty(path) || !string.Equals(playing, path, StringComparison.Ordinal))
                return TagWriteOutcome("stale_track", string.Empty);

            var readType = (Plugin.MetaDataType)readField;
            var previous = ReadEditedTag(path, readType);
            if (!_api.Library_SetFileTag(path, (Plugin.MetaDataType)field, value ?? string.Empty))
                return TagWriteOutcome("failed", "MusicBee did not accept the value");
            if (!_api.Library_CommitTagsToFile(path))
                return TagWriteOutcome("failed", "MusicBee could not write the file");

            _api.MB_RefreshPanels();
            return new TagWriteResult
            {
                outcome = "written",
                value = ReadEditedTag(path, readType),
                previous = previous,
                reason = string.Empty,
            };
        }

        /// <summary>The playing track's fields as they are now.</summary>
        /// <remarks>
        ///     MusicBee's now-playing tags keep the values a track started with, so a file
        ///     is read through the library, which sees an edit at once. A stream has no file,
        ///     and its now-playing tags are the song on air rather than the station's entry.
        /// </remarks>
        private bool ReadPlayingTags(string path, Plugin.MetaDataType[] fields, out string[] results)
        {
            var isFile = !string.IsNullOrEmpty(path) && path.IndexOf("://", StringComparison.Ordinal) < 0;
            if (isFile && LibraryDataProvider.ReadFileTags(_api, path, fields, out results))
                return true;
            if (_api.NowPlaying_GetFileTags(fields, out results))
                return true;
            return fields.Length > 0 && fields[fields.Length - 1] == Plugin.MetaDataType.Genres
                   && _api.NowPlaying_GetFileTags(fields.Take(fields.Length - 1).ToArray(), out results);
        }

        private static TagWriteResult TagWriteOutcome(string outcome, string reason) =>
            new TagWriteResult { outcome = outcome, value = string.Empty, previous = string.Empty, reason = reason };

        private static Plugin.MetaDataType[] ToMetaDataTypes(List<int> fields)
        {
            var types = new Plugin.MetaDataType[fields?.Count ?? 0];
            for (var i = 0; i < types.Length; i++)
                types[i] = (Plugin.MetaDataType)fields[i];
            return types;
        }

        #endregion

        #region Helper Methods

        /// <summary>
        ///     Safely retrieves a result from a string array with bounds checking.
        /// </summary>
        private static string SafeGetResult(bool success, string[] results, int index)
        {
            return success && results != null && results.Length > index
                ? results[index] ?? string.Empty
                : string.Empty;
        }

        #endregion
    }
}
