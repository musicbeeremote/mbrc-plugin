using MessagePack;

namespace MusicBeePlugin.Ffi
{
    internal static class Msgpack
    {
        private static readonly MessagePackSerializerOptions Options =
            new MessagePackSerializerOptions(MessagePackFormatterFactory.Default.WithContractless());

        public static byte[] Serialize<T>(T value) => MessagePackSerializer.Serialize(value, Options);

        public static T Deserialize<T>(byte[] bytes) => MessagePackSerializer.Deserialize<T>(bytes, Options);
    }
}
