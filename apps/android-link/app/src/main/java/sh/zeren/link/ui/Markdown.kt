package sh.zeren.link.ui

/** A small Markdown reader for agent replies: headings, paragraphs, lists, quotes, rules and fenced code. */
sealed interface Block {
    data class Paragraph(val spans: List<Span>) : Block
    data class Heading(val level: Int, val spans: List<Span>) : Block
    data class Code(val language: String, val text: String) : Block
    data class Bullets(val items: List<List<Span>>) : Block
    data class Numbered(val items: List<List<Span>>) : Block
    data class Quote(val spans: List<Span>) : Block
    data object Rule : Block
}

sealed interface Span {
    data class Text(val text: String) : Span
    data class Bold(val text: String) : Span
    data class Italic(val text: String) : Span
    data class Code(val text: String) : Span
    data class Link(val label: String, val url: String) : Span
}

object Markdown {
    fun parse(source: String): List<Block> {
        val blocks = mutableListOf<Block>()
        val lines = source.replace("\r\n", "\n").split('\n')
        var i = 0
        val paragraph = StringBuilder()
        fun flush() {
            if (paragraph.isNotBlank()) blocks += Block.Paragraph(spans(paragraph.toString().trim()))
            paragraph.clear()
        }
        while (i < lines.size) {
            val line = lines[i]
            val trimmed = line.trim()
            when {
                trimmed.startsWith("```") || trimmed.startsWith("~~~") -> {
                    flush()
                    val fence = trimmed.take(3)
                    val language = trimmed.drop(3).trim()
                    val body = mutableListOf<String>()
                    i++
                    // An unclosed fence (a reply still streaming) shows what has arrived.
                    while (i < lines.size && !lines[i].trim().startsWith(fence)) body += lines[i++]
                    blocks += Block.Code(language, body.joinToString("\n"))
                }
                trimmed.isEmpty() -> flush()
                trimmed.matches(Regex("(-{3,}|\\*{3,}|_{3,})")) -> { flush(); blocks += Block.Rule }
                trimmed.startsWith("#") && trimmed.dropWhile { it == '#' }.startsWith(" ") && trimmed.takeWhile { it == '#' }.length <= 6 -> {
                    flush()
                    val level = trimmed.takeWhile { it == '#' }.length
                    blocks += Block.Heading(level, spans(trimmed.drop(level).trim()))
                }
                trimmed.startsWith("> ") || trimmed == ">" -> {
                    flush()
                    val quote = mutableListOf<String>()
                    while (i < lines.size && lines[i].trim().startsWith(">")) quote += lines[i++].trim().removePrefix(">").trim()
                    i--
                    blocks += Block.Quote(spans(quote.joinToString("\n")))
                }
                bullet(trimmed) != null -> {
                    flush()
                    val items = mutableListOf<List<Span>>()
                    while (i < lines.size && bullet(lines[i].trim()) != null) items += spans(bullet(lines[i].trim())!!)
                        .also { i++ }
                    i--
                    blocks += Block.Bullets(items)
                }
                numbered(trimmed) != null -> {
                    flush()
                    val items = mutableListOf<List<Span>>()
                    while (i < lines.size && numbered(lines[i].trim()) != null) items += spans(numbered(lines[i].trim())!!)
                        .also { i++ }
                    i--
                    blocks += Block.Numbered(items)
                }
                else -> {
                    if (paragraph.isNotEmpty()) paragraph.append('\n')
                    paragraph.append(trimmed)
                }
            }
            i++
        }
        flush()
        return blocks
    }

    private fun bullet(line: String): String? =
        if (line.length > 2 && (line[0] == '-' || line[0] == '*' || line[0] == '+') && line[1] == ' ') line.drop(2).trim() else null

    private fun numbered(line: String): String? {
        val digits = line.takeWhile { it.isDigit() }
        return if (digits.isNotEmpty() && digits.length <= 3 && line.drop(digits.length).startsWith(". ")) line.drop(digits.length + 2).trim() else null
    }

    /** `code`, **bold**, *italic* / _italic_ and [label](url). Anything unclosed stays plain text. */
    fun spans(text: String): List<Span> {
        val out = mutableListOf<Span>()
        val plain = StringBuilder()
        fun flush() {
            if (plain.isNotEmpty()) out += Span.Text(plain.toString())
            plain.clear()
        }
        var i = 0
        while (i < text.length) {
            val c = text[i]
            val rest = text.substring(i)
            fun closing(marker: String, from: Int = i + marker.length): Int = text.indexOf(marker, from).takeIf { it > from }  ?: -1
            when {
                c == '`' && closing("`") >= 0 -> { flush(); val end = closing("`"); out += Span.Code(text.substring(i + 1, end)); i = end + 1 }
                rest.startsWith("**") && closing("**") >= 0 -> { flush(); val end = closing("**"); out += Span.Bold(text.substring(i + 2, end)); i = end + 2 }
                (c == '*' || c == '_') && i + 1 < text.length && !text[i + 1].isWhitespace() && closing(c.toString()) >= 0 &&
                    (i == 0 || !text[i - 1].isLetterOrDigit()) -> {
                    flush(); val end = closing(c.toString()); out += Span.Italic(text.substring(i + 1, end)); i = end + 1
                }
                c == '[' -> {
                    val mid = text.indexOf("](", i)
                    val end = if (mid > 0) text.indexOf(')', mid) else -1
                    if (mid > 0 && end > mid) {
                        flush(); out += Span.Link(text.substring(i + 1, mid), text.substring(mid + 2, end)); i = end + 1
                    } else { plain.append(c); i++ }
                }
                else -> { plain.append(c); i++ }
            }
        }
        flush()
        return out
    }
}
