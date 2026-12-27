package app.pocket.mail

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color as Paint
import android.net.Uri
import android.util.Base64
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts.PickVisualMedia
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.io.ByteArrayOutputStream
import kotlin.math.min
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private val LOGO = Regex("<img [^>]*src=\"data:image/[^>]*>")
private val DATA = Regex("base64,([^\"]+)")

fun logoIn(html: String) = LOGO.find(html)?.value.orEmpty()

/** Signature composée sur le téléphone : du texte, puis un logo facultatif. Sans logo, elle reste en texte simple. */
fun Account.signed(text: String, logo: String) = copy(
    signature = text, signatureHtml = if (logo.isEmpty()) "" else (if (text.isBlank()) "" else paragraphs(text)) + "<p>$logo</p>",
)

private fun picture(logo: String): Bitmap? = runCatching {
    val raw = Base64.decode(DATA.find(logo)!!.groupValues[1], Base64.DEFAULT)
    BitmapFactory.decodeByteArray(raw, 0, raw.size)
}.getOrNull()

/** Réduit l'image, qui part avec chaque message ; deux fois la taille affichée, pour les écrans fins. */
suspend fun logo(context: Context, uri: Uri): String {
    val data = read(context, uri)
    return withContext(Dispatchers.Default) {
        val o = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(data, 0, data.size, o)
        check(o.outWidth > 0 && o.outHeight > 0) { "Image illisible." }
        o.inSampleSize = 1
        while (min(o.outWidth / 480, o.outHeight / 200) >= o.inSampleSize * 2) o.inSampleSize *= 2
        o.inJustDecodeBounds = false
        val full = checkNotNull(BitmapFactory.decodeByteArray(data, 0, data.size, o)) { "Image illisible." }
        val scale = minOf(1f, 480f / full.width, 200f / full.height)
        val small = Bitmap.createScaledBitmap(full, maxOf(1, (full.width * scale).roundToInt()), maxOf(1, (full.height * scale).roundToInt()), true)
        fun pack(b: Bitmap, f: Bitmap.CompressFormat) = ByteArrayOutputStream().also { b.compress(f, 85, it) }.toByteArray()
        var mime = "png"
        var out = pack(small, Bitmap.CompressFormat.PNG)
        if (out.size > 110_000) {
            // Photo : le JPEG est bien plus léger, mais sans transparence.
            val flat = Bitmap.createBitmap(small.width, small.height, Bitmap.Config.ARGB_8888)
            android.graphics.Canvas(flat).apply { drawColor(Paint.WHITE); drawBitmap(small, 0f, 0f, null) }
            mime = "jpeg"
            out = pack(flat, Bitmap.CompressFormat.JPEG)
        }
        "<img src=\"data:image/$mime;base64,${Base64.encodeToString(out, Base64.NO_WRAP)}\" alt=\"\" width=\"${maxOf(1, small.width / 2)}\">"
    }
}

/** Fond blanc : c'est ainsi que les correspondants verront le logo. */
@Composable
private fun Logo(logo: String) {
    val b = remember(logo) { picture(logo) } ?: return
    Box(Modifier.clip(radius).background(Color.White).padding(10.dp)) { Image(b.asImageBitmap(), "Logo de la signature", Modifier.heightIn(max = 80.dp)) }
}

@Composable
fun SignatureFields(s: State, form: Account, onChange: (Account) -> Unit) {
    val context = LocalContext.current
    val logo = logoIn(form.signatureHtml)
    // La mise en forme faite sur PC ne survit pas à une modification ici.
    val rich = remember(form.signatureHtml) { Regex("<(?!/?(p|br|img)\\b)", RegexOption.IGNORE_CASE).containsMatchIn(form.signatureHtml) }
    val pick = rememberLauncherForActivityResult(PickVisualMedia()) { uri -> if (uri != null) s.run { onChange(form.signed(form.signature, logo(context, uri))) } }
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Field(form.signature, { onChange(form.signed(it, logo)) }, "Signature", lines = 3)
        if (rich) Help("Mise en forme sur PC. La modifier ici la simplifie.")
        if (logo.isNotEmpty()) Logo(logo)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Btn(if (logo.isEmpty()) "Ajouter un logo" else "Changer le logo", kind = Kind.Ghost, icon = Icons.image) { pick.launch(PickVisualMediaRequest(PickVisualMedia.ImageOnly)) }
            if (logo.isNotEmpty()) Btn("Retirer", kind = Kind.Ghost) { onChange(form.signed(form.signature, "")) }
        }
    }
}

/** Rappelle, sous le message en cours, la signature mise en forme qui sera ajoutée. */
@Composable
fun Signature(html: String, onRemove: () -> Unit) = Row(
    Modifier.fillMaxWidth().clip(radius).border(1.dp, c.border, radius).padding(start = 12.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
) {
    Text("Votre signature sera ajoutée", Modifier.weight(1f).padding(vertical = 14.dp), color = c.muted, fontSize = 14.sp)
    Logo(logoIn(html))
    Tap(Icons.x, "Ne pas signer ce message", onClick = onRemove)
}
