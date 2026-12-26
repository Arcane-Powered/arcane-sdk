// SPDX-License-Identifier: MIT OR Apache-2.0
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Text;

namespace ArcanePowered.Json
{
    internal enum ArcaneJsonKind
    {
        Null,
        Bool,
        Number,
        String,
        Array,
        Object,
    }

    // Hand-rolled: JsonUtility cannot tell null from 0, and the SDK takes no dependency.
    internal sealed class ArcaneJson
    {
        private static readonly ArcaneJson NullNode = new ArcaneJson(ArcaneJsonKind.Null);
        private static readonly List<ArcaneJson> NoItems = new List<ArcaneJson>();

        private readonly ArcaneJsonKind _kind;
        private readonly bool _bool;
        private readonly string _text;
        private readonly List<ArcaneJson> _items;
        private readonly Dictionary<string, ArcaneJson> _members;

        private ArcaneJson(ArcaneJsonKind kind)
        {
            _kind = kind;
        }

        private ArcaneJson(bool value)
        {
            _kind = ArcaneJsonKind.Bool;
            _bool = value;
        }

        private ArcaneJson(ArcaneJsonKind kind, string text)
        {
            _kind = kind;
            _text = text;
        }

        private ArcaneJson(List<ArcaneJson> items)
        {
            _kind = ArcaneJsonKind.Array;
            _items = items;
        }

        private ArcaneJson(Dictionary<string, ArcaneJson> members)
        {
            _kind = ArcaneJsonKind.Object;
            _members = members;
        }

        internal ArcaneJsonKind Kind
        {
            get { return _kind; }
        }

        internal bool IsNull
        {
            get { return _kind == ArcaneJsonKind.Null; }
        }

        internal IList<ArcaneJson> Items
        {
            get { return _items ?? NoItems; }
        }

        internal ArcaneJson this[string key]
        {
            get
            {
                ArcaneJson value;
                if (_members != null && _members.TryGetValue(key, out value))
                {
                    return value;
                }

                return NullNode;
            }
        }

        internal string AsString(string fallback = null)
        {
            return _kind == ArcaneJsonKind.String ? _text : fallback;
        }

        internal bool AsBool(bool fallback = false)
        {
            return _kind == ArcaneJsonKind.Bool ? _bool : fallback;
        }

        internal long AsLong(long fallback = 0)
        {
            long parsed;
            if (_kind == ArcaneJsonKind.Number &&
                long.TryParse(_text, NumberStyles.Integer, CultureInfo.InvariantCulture, out parsed))
            {
                return parsed;
            }

            double asDouble;
            if (_kind == ArcaneJsonKind.Number &&
                double.TryParse(_text, NumberStyles.Float, CultureInfo.InvariantCulture, out asDouble))
            {
                return (long)asDouble;
            }

            return fallback;
        }

        internal long? AsNullableLong()
        {
            return _kind == ArcaneJsonKind.Number ? AsLong() : (long?)null;
        }

        internal float? AsNullableFloat()
        {
            double parsed;
            if (_kind == ArcaneJsonKind.Number &&
                double.TryParse(_text, NumberStyles.Float, CultureInfo.InvariantCulture, out parsed))
            {
                return (float)parsed;
            }

            return null;
        }

        internal IEnumerable<KeyValuePair<string, ArcaneJson>> Members()
        {
            if (_members == null)
            {
                yield break;
            }

            foreach (var member in _members)
            {
                yield return member;
            }
        }

        internal static ArcaneJson Parse(string text)
        {
            if (text == null)
            {
                throw new FormatException("Cannot parse a null JSON document.");
            }

            int index = 0;
            SkipWhitespace(text, ref index);
            ArcaneJson value = ParseValue(text, ref index, 0);
            SkipWhitespace(text, ref index);
            if (index != text.Length)
            {
                throw new FormatException("Trailing content after the JSON value at index " + index + ".");
            }

            return value;
        }

        internal static bool TryParse(string text, out ArcaneJson value)
        {
            try
            {
                value = Parse(text);
                return true;
            }
            catch (FormatException)
            {
                value = NullNode;
                return false;
            }
        }

        private const int MaxDepth = 64;

        private static ArcaneJson ParseValue(string text, ref int index, int depth)
        {
            if (index >= text.Length)
            {
                throw new FormatException("Unexpected end of JSON document.");
            }

            char c = text[index];
            switch (c)
            {
                case '{':
                    if (depth + 1 > MaxDepth)
                    {
                        throw new FormatException("JSON nesting exceeds maximum depth of " + MaxDepth + ".");
                    }
                    return ParseObject(text, ref index, depth + 1);
                case '[':
                    if (depth + 1 > MaxDepth)
                    {
                        throw new FormatException("JSON nesting exceeds maximum depth of " + MaxDepth + ".");
                    }
                    return ParseArray(text, ref index, depth + 1);
                case '"':
                    return new ArcaneJson(ArcaneJsonKind.String, ParseString(text, ref index));
                case 't':
                    Expect(text, ref index, "true");
                    return new ArcaneJson(true);
                case 'f':
                    Expect(text, ref index, "false");
                    return new ArcaneJson(false);
                case 'n':
                    Expect(text, ref index, "null");
                    return NullNode;
                default:
                    return new ArcaneJson(ArcaneJsonKind.Number, ParseNumber(text, ref index));
            }
        }

        private static ArcaneJson ParseObject(string text, ref int index, int depth)
        {
            index++;
            var members = new Dictionary<string, ArcaneJson>(StringComparer.Ordinal);
            SkipWhitespace(text, ref index);

            if (index < text.Length && text[index] == '}')
            {
                index++;
                return new ArcaneJson(members);
            }

            while (true)
            {
                SkipWhitespace(text, ref index);
                if (index >= text.Length || text[index] != '"')
                {
                    throw new FormatException("Expected a member name at index " + index + ".");
                }

                string key = ParseString(text, ref index);
                SkipWhitespace(text, ref index);
                if (index >= text.Length || text[index] != ':')
                {
                    throw new FormatException("Expected ':' at index " + index + ".");
                }

                index++;
                SkipWhitespace(text, ref index);
                members[key] = ParseValue(text, ref index, depth);
                SkipWhitespace(text, ref index);

                if (index >= text.Length)
                {
                    throw new FormatException("Unterminated JSON object.");
                }

                if (text[index] == ',')
                {
                    index++;
                    continue;
                }

                if (text[index] == '}')
                {
                    index++;
                    return new ArcaneJson(members);
                }

                throw new FormatException("Expected ',' or '}' at index " + index + ".");
            }
        }

        private static ArcaneJson ParseArray(string text, ref int index, int depth)
        {
            index++;
            var items = new List<ArcaneJson>();
            SkipWhitespace(text, ref index);

            if (index < text.Length && text[index] == ']')
            {
                index++;
                return new ArcaneJson(items);
            }

            while (true)
            {
                SkipWhitespace(text, ref index);
                items.Add(ParseValue(text, ref index, depth));
                SkipWhitespace(text, ref index);

                if (index >= text.Length)
                {
                    throw new FormatException("Unterminated JSON array.");
                }

                if (text[index] == ',')
                {
                    index++;
                    continue;
                }

                if (text[index] == ']')
                {
                    index++;
                    return new ArcaneJson(items);
                }

                throw new FormatException("Expected ',' or ']' at index " + index + ".");
            }
        }

        private static string ParseString(string text, ref int index)
        {
            index++;
            var builder = new StringBuilder();

            while (true)
            {
                if (index >= text.Length)
                {
                    throw new FormatException("Unterminated JSON string.");
                }

                char c = text[index++];
                if (c == '"')
                {
                    return builder.ToString();
                }

                if (c != '\\')
                {
                    builder.Append(c);
                    continue;
                }

                if (index >= text.Length)
                {
                    throw new FormatException("Unterminated JSON escape.");
                }

                char escape = text[index++];
                switch (escape)
                {
                    case '"': builder.Append('"'); break;
                    case '\\': builder.Append('\\'); break;
                    case '/': builder.Append('/'); break;
                    case 'b': builder.Append('\b'); break;
                    case 'f': builder.Append('\f'); break;
                    case 'n': builder.Append('\n'); break;
                    case 'r': builder.Append('\r'); break;
                    case 't': builder.Append('\t'); break;
                    case 'u':
                        if (index + 4 > text.Length)
                        {
                            throw new FormatException("Truncated \\u escape at index " + index + ".");
                        }

                        int code;
                        if (!int.TryParse(
                                text.Substring(index, 4),
                                NumberStyles.HexNumber,
                                CultureInfo.InvariantCulture,
                                out code))
                        {
                            throw new FormatException("Malformed \\u escape at index " + index + ".");
                        }

                        builder.Append((char)code);
                        index += 4;
                        break;
                    default:
                        throw new FormatException("Unknown escape '\\" + escape + "' at index " + (index - 1) + ".");
                }
            }
        }

        private static string ParseNumber(string text, ref int index)
        {
            int start = index;

            if (index < text.Length && (text[index] == '-' || text[index] == '+'))
            {
                index++;
            }

            while (index < text.Length)
            {
                char c = text[index];
                if ((c >= '0' && c <= '9') || c == '.' || c == 'e' || c == 'E' || c == '+' || c == '-')
                {
                    index++;
                    continue;
                }

                break;
            }

            if (index == start)
            {
                throw new FormatException("Expected a JSON value at index " + start + ".");
            }

            return text.Substring(start, index - start);
        }

        private static void Expect(string text, ref int index, string literal)
        {
            if (index + literal.Length > text.Length ||
                string.CompareOrdinal(text, index, literal, 0, literal.Length) != 0)
            {
                throw new FormatException("Expected '" + literal + "' at index " + index + ".");
            }

            index += literal.Length;
        }

        private static void SkipWhitespace(string text, ref int index)
        {
            while (index < text.Length)
            {
                char c = text[index];
                if (c == ' ' || c == '\t' || c == '\n' || c == '\r')
                {
                    index++;
                    continue;
                }

                break;
            }
        }
    }
}
