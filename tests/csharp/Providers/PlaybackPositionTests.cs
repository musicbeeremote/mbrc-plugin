using MusicBeePlugin;
using MusicBeePlugin.Providers;
using Xunit;

namespace MusicBeeRemote.Core.Tests.Providers
{
    public class PlaybackPositionTests
    {
        [Theory]
        [InlineData(58, true, 1200, Plugin.MusicBeeVersion.v3_6)]
        [InlineData(59, true, 1000, Plugin.MusicBeeVersion.v3_7)]
        [InlineData(59, false, 1200, Plugin.MusicBeeVersion.v3_7)]
        public void BothProvidersUseAudiblePositionWhenAvailable(int revision, bool available, int expected,
            Plugin.MusicBeeVersion version)
        {
            var api = new Plugin.MusicBeeApiInterface
            {
                ApiRevision = (short)revision,
                Player_GetPosition = () => 1200,
                NowPlaying_GetDuration = () => 5000
            };
            if (available)
                api.Player_GetAudiblePosition = () => 1000;

            Assert.Equal(version, api.MusicBeeVersion);
            Assert.Equal(expected, new PlayerDataProvider(api).GetPosition());
            var position = new TrackDataProvider(api).GetPlaybackPosition();
            Assert.Equal(expected, position.current);
            Assert.Equal(5000, position.total);
        }
    }
}
