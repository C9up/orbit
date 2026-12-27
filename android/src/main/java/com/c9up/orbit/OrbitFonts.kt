package com.c9up.orbit

import android.content.res.AssetManager
import android.graphics.Paint
import android.graphics.Typeface
import android.graphics.fonts.Font
import android.graphics.fonts.FontFamily
import android.graphics.fonts.FontStyle
import android.os.Build
import android.util.Log
import org.json.JSONArray
import java.util.concurrent.ConcurrentHashMap

/**
 * The app's own typefaces: the `@font-face`s of its stylesheet, whose files
 * `ream android:*` put in the APK's assets and listed in
 * `orbit-fonts/fonts.json` (WOFF and WOFF2 decoded into TrueType).
 *
 * A text's family is one of them, or a system family (`sans-serif`, `serif`,
 * `monospace`). Texts are measured off the UI thread: everything here may be
 * called from any thread.
 *
 * A variable file (a weight range) is set at its weight through a paint
 * (`Paint.setFontVariationSettings`), once, into the typeface kept:
 * `Font.Builder.setFontVariationSettings` is ignored on the Redmi Note 11
 * (Android 13), every source tried (asset, buffer, file), and a 600 drew as
 * a 400 (story 01-12).
 */
object OrbitFonts {
  private const val LIST = "orbit-fonts/fonts.json"
  private const val TAG = "OrbitFonts"

  internal class Face(val family: String, val low: Int, val high: Int, val italic: Boolean, val file: String)

  @Volatile private var assets: AssetManager? = null
  /** Read once the assets are known: a text measured before keeps the system's font. */
  @Volatile private var list: Map<String, List<Face>>? = null
  private val faces: Map<String, List<Face>>
    get() = list ?: synchronized(this) {
      list ?: (if (assets == null) return emptyMap() else read().also { list = it })
    }
  /** By family, weight and italic: a typeface is built once. */
  private val built = ConcurrentHashMap<String, Typeface>()

  /**
   * With the app, before any text is measured (`OrbitModules.start`), and
   * again when an activity attaches, for an app that does not start the
   * registry. The first one stays.
   */
  @JvmStatic
  fun start(assets: AssetManager) {
    if (this.assets == null) this.assets = assets
  }

  private fun read(): Map<String, List<Face>> {
    val assets = assets ?: return emptyMap()
    val text = try {
      assets.open(LIST).bufferedReader().use { it.readText() }
    } catch (_: java.io.IOException) {
      // An app without `@font-face`: no list.
      return emptyMap()
    }
    val list = JSONArray(text)
    return (0 until list.length()).map { i ->
      val f = list.getJSONObject(i)
      val weight = f.optJSONArray("weight")
      Face(
        f.getString("family"),
        weight?.optInt(0, 400) ?: 400,
        weight?.optInt(1, 400) ?: 400,
        f.optBoolean("italic", false),
        f.getString("file"),
      )
    }.groupBy { it.family.lowercase() }
  }

  /**
   * The typeface `family` draws at `weight` (CSS, 1..1000) and `italic` in;
   * null: the platform's default typeface at that weight is right.
   */
  fun typeface(family: String, weight: Int, italic: Boolean): Typeface? {
    val own = if (family.isEmpty()) null else faces[family.lowercase()]
    if (own == null) return system(family, weight, italic)
    val key = "$family|$weight|$italic"
    built[key]?.let { return it }
    val made = try {
      build(own, weight, italic)
    } catch (e: RuntimeException) {
      // A file the platform cannot read: the system's typeface.
      Log.w(TAG, "$family: ${e.message}")
      null
    } ?: system("sans-serif", weight, italic)
    if (made != null) built[key] = made
    return made
  }

  /** A system family, at the weight when the platform takes one (API 28). */
  private fun system(family: String, weight: Int, italic: Boolean): Typeface? {
    val base = when (family) {
      "monospace" -> Typeface.MONOSPACE
      "serif" -> Typeface.SERIF
      else -> null
    }
    if (base == null && weight == 400 && !italic) return null
    val from = base ?: Typeface.DEFAULT
    return if (Build.VERSION.SDK_INT >= 28) {
      Typeface.create(from, weight, italic)
    } else {
      Typeface.create(from, (if (weight >= 600) Typeface.BOLD else 0) or (if (italic) Typeface.ITALIC else 0))
    }
  }

  /**
   * CSS's font matching, in short: the faces of the style asked (else the
   * others), then those whose weight range holds the weight, else the
   * nearest on the side CSS looks at first. Several faces left are the subsets one family is split in
   * (`unicode-range`): chained, each drawing what the ones before lack.
   */
  internal fun pick(own: List<Face>, weight: Int, italic: Boolean): List<Face> {
    val styled = own.filter { it.italic == italic }.ifEmpty { own }
    val holding = styled.filter { weight in it.low..it.high }
    if (holding.isNotEmpty()) return holding
    // The end of a face's range on the side of the weight.
    val end = { f: Face -> if (f.low > weight) f.low else f.high }
    val ends = styled.map(end)
    val lighter = ends.filter { it < weight }.maxOrNull()
    val heavier = ends.filter { it > weight }.minOrNull()
    // Below 400 the lighter ones first, above 500 the heavier ones; from 400
    // to 500, the heavier ones up to 500, then the lighter ones.
    val heavierFirst = weight > 500 || (weight >= 400 && heavier != null && heavier <= 500)
    val nearest = if (heavierFirst) heavier ?: lighter else lighter ?: heavier
    return styled.filter { end(it) == nearest }
  }

  private fun build(own: List<Face>, weight: Int, italic: Boolean): Typeface? {
    val assets = assets ?: return null
    val chosen = pick(own, weight, italic)
    // The weight a face is declared at: one in its range, so that the
    // platform does not draw it bold on top.
    val wght = { f: Face -> weight.coerceIn(f.low, f.high) }
    // A variable file (a range) at the weight, on its `wght` axis.
    val variation = chosen.firstOrNull { it.low < it.high }?.let { "'wght' ${wght(it)}" }
    if (Build.VERSION.SDK_INT >= 29) {
      val families = chosen.map { f ->
        val font = Font.Builder(assets, f.file)
          .setWeight(wght(f))
          .setSlant(if (f.italic) FontStyle.FONT_SLANT_ITALIC else FontStyle.FONT_SLANT_UPRIGHT)
          .build()
        FontFamily.Builder(font).build()
      }
      val builder = Typeface.CustomFallbackBuilder(families.first())
      families.drop(1).forEach { builder.addCustomFallback(it) }
      val typeface = builder
        .setSystemFallback("sans-serif")
        .setStyle(FontStyle(weight, if (italic) FontStyle.FONT_SLANT_ITALIC else FontStyle.FONT_SLANT_UPRIGHT))
        .build()
      return varied(typeface, variation)
    }
    // Before API 29 a typeface is one file: the first subset, the system's
    // font for what it lacks.
    val f = chosen.first()
    if (Build.VERSION.SDK_INT >= 26) {
      return varied(Typeface.Builder(assets, f.file).setWeight(wght(f)).setItalic(italic).build(), variation)
    }
    // API 24 and 25: no variation; a weight the file is not drawn bold.
    val tf = Typeface.createFromAsset(assets, f.file)
    val bold = weight >= 600 && f.high < 600
    val slant = italic && !f.italic
    return if (bold || slant) {
      Typeface.create(tf, (if (bold) Typeface.BOLD else 0) or (if (slant) Typeface.ITALIC else 0))
    } else {
      tf
    }
  }

  /**
   * `typeface` at `variation`, applied by a paint, which derives a typeface
   * that keeps it (API 26): a paint that only sets it draws at that weight.
   */
  private fun varied(typeface: Typeface, variation: String?): Typeface {
    if (variation == null || Build.VERSION.SDK_INT < 26) return typeface
    val paint = Paint()
    paint.typeface = typeface
    paint.fontVariationSettings = variation
    return paint.typeface
  }
}

