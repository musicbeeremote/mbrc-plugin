using System;
using System.Linq;
using AwesomeAssertions;
using MusicBeePlugin;
using MusicBeePlugin.Providers;
using Xunit;

namespace MusicBeeRemote.Core.Tests.Providers
{
    public class GenreFieldTests
    {
        [Fact]
        public void RejectedPluralFieldRetriesTheOriginalFields()
        {
            var api = new Plugin.MusicBeeApiInterface
            {
                NowPlaying_GetFileUrl = () => "a.flac",
                Library_GetFileProperty = (path, field) => string.Empty,
                Library_GetFileTags = (string path, Plugin.MetaDataType[] fields, out string[] values) =>
                {
                    values = fields.Select(field => field == Plugin.MetaDataType.Genre ? "Rock; Jazz" : "").ToArray();
                    return !fields.Contains(Plugin.MetaDataType.Genres);
                },
            };
            var library = new LibraryDataProvider(api);
            var fieldsToRead = new System.Collections.Generic.List<int> { 59, 143 };
            var paths = new[] { "a.flac" };
            library.GetTrackTags(paths).Single().genres.Should().Be("Rock; Jazz");
            library.GetTagsForPaths(fieldsToRead, paths).Single().values[0].Should().Be("Rock; Jazz");
            new TrackDataProvider(api).GetNowPlayingTags(fieldsToRead).values[0].Should().Be("Rock; Jazz");
        }

        [Fact]
        public void ARefusedGenreWriteDoesNotCommitOrRefresh()
        {
            var api = new Plugin.MusicBeeApiInterface
            {
                NowPlaying_GetFileUrl = () => "a.flac",
                Library_GetFileTag = (path, field) => "Rock",
                Library_SetFileTag = (path, field, value) => false,
            };
            var result = new TrackDataProvider(api).WriteNowPlayingTag("a.flac", 59, 59, "Rock; Jazz");
            result.outcome.Should().Be("failed");
        }

        [Theory]
        [InlineData("Jazz\0Fusion", "Jazz; Fusion")]
        [InlineData(" ; ", "Rock")]
        [InlineData(null, "Rock")]
        public void LibraryKeepsTheLegacyFieldAndReadsTheGenreList(string genres, string expected)
        {
            var api = new Plugin.MusicBeeApiInterface
            {
                Library_GetFileProperty = (path, field) => string.Empty,
                Library_GetFileTags = (string path, Plugin.MetaDataType[] fields, out string[] values) =>
                {
                    values = new string[fields.Length];
                    values[Array.IndexOf(fields, Plugin.MetaDataType.Genre)] = "Rock";
                    values[Array.IndexOf(fields, Plugin.MetaDataType.Genres)] = genres;
                    return true;
                },
            };
            var row = new LibraryDataProvider(api).GetTrackTags(new[] { "a.flac" }).Single();
            row.genre.Should().Be("Rock");
            row.genres.Should().Be(expected);
        }

        [Theory]
        [InlineData("Rock; Jazz", "Rock\0Jazz", "Rock; Jazz")]
        [InlineData("Rock; Jazz", null, "Rock; Jazz")]
        [InlineData("", "", "")]
        public void SavingGenresWritesTheWholeListToGenreAndReadsBackTheCommittedValues(
            string sent, string genres, string expected)
        {
            var display = string.IsNullOrEmpty(genres) ? sent : "Rock";
            var committed = false;
            var writes = 0;
            var api = new Plugin.MusicBeeApiInterface
            {
                NowPlaying_GetFileUrl = () => "a.flac",
                Library_GetFileTag = (path, field) => field == Plugin.MetaDataType.Genres
                    ? (committed ? genres : "Rock; Metal")
                    : (committed ? display : "Rock"),
                Library_SetFileTag = (path, field, value) =>
                {
                    field.Should().Be(Plugin.MetaDataType.Genre);
                    value.Should().Be(sent);
                    writes++;
                    return true;
                },
                Library_CommitTagsToFile = path => committed = true,
                MB_RefreshPanels = () => { },
            };
            var result = new TrackDataProvider(api).WriteNowPlayingTag("a.flac", 59, 59, sent);
            writes.Should().Be(1);
            result.previous.Should().Be("Rock; Metal");
            result.value.Should().Be(expected);
        }
    }
}
