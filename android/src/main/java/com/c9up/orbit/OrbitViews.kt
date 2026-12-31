package com.c9up.orbit

import android.content.Context
import android.os.Build
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.text.Layout
import android.text.SpannableStringBuilder
import android.text.Spanned
import android.text.StaticLayout
import android.text.TextPaint
import android.text.style.AbsoluteSizeSpan
import android.text.style.ForegroundColorSpan
import android.text.style.LineHeightSpan
import android.text.style.StyleSpan
import android.text.style.MetricAffectingSpan
import android.util.DisplayMetrics
import android.util.TypedValue
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.widget.ScrollView
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.text.BreakIterator
import kotlin.math.ceil
import kotlin.math.max

/** A host view whose frame and look come from orbit-host, not from Android layout. */
interface Framed {
  fun setFrame(x: Float, y: Float, w: Float, h: Float)
  fun setLook(background: Int, borderColor: Int, border: OrbitSides, radius: Float, opacity: Float)
}

fun View.applyFrame(frame: FloatArray) {
  val l = frame[0].toInt()
  val t = frame[1].toInt()
  val r = (frame[0] + frame[2]).toInt()
  val b = (frame[1] + frame[3]).toInt()
  val moved = l != left || t != top || r != right || b != bottom
  // Always: a view that asked for a layout (an input's new text) gets it here.
  layout(l, t, r, b)
  if (moved) OrbitInk.changed(this)
}

fun View.applyLook(fill: Int, borderColor: Int, border: OrbitSides, radius: Float, opacity: Float) {
  OrbitEffects.setRadius(this, radius)
  OrbitEffects.setOpaque(this, fill ushr 24 == 0xff && opacity >= 1f)
  OrbitEffects.setFill(this, fill)
  invalidateOutline()
  val gradient = OrbitEffects.gradientOf(this)
  background = when {
    fill == 0 && gradient == null && border.none -> null
    gradient != null || !border.uniform -> OrbitBackground(fill, borderColor, border, radius, gradient)
    else -> GradientDrawable().apply {
      setColor(fill)
      cornerRadius = radius
      if (!border.none) setStroke(ceil(border.top).toInt(), borderColor)
    }
  }
  alpha = opacity
}

/**
 * Clip a view to its own (rounded) box, whatever its parent does. On Android
 * a view is clipped to its bounds by its parent's `clipChildren`, which
 * orbit's boxes turn off (CSS's overflow is visible): a scroll view and a
 * text field, which scroll their content inside them, clip themselves.
 */
fun View.clipToOwnBox() {
  outlineProvider = object : android.view.ViewOutlineProvider() {
    override fun getOutline(view: View, outline: android.graphics.Outline) {
      val radius = OrbitEffects.radiusOf(view)
      outline.setRoundRect(0, 0, view.width, view.height, minOf(radius, minOf(view.width, view.height) / 2f))
    }
  }
  clipToOutline = true
}

fun frameOf(view: View): FloatArray? =
  (view as? OrbitBox)?.frame ?: (view as? OrbitTextView)?.frame ?: (view as? OrbitScroll)?.frame
    ?: (view as? OrbitInput)?.frame ?: (view as? OrbitImage)?.frame

/** Native scrolling: the content child's frame (from orbit-host) sets the range. */
class OrbitScroll(context: Context) : ScrollView(context), Framed {
  val frame = FloatArray(4)

  init {
    isVerticalScrollBarEnabled = false
    overScrollMode = OVER_SCROLL_NEVER
    clipToOwnBox()
    // The offset, in dp, for what reads it in JS (a lazy list picks its rows by it).
    setOnScrollChangeListener { _, _, y, _, _ ->
      (tag as? Int)?.let { OrbitHost.nativeDispatch(it, "topScroll", 0f, y / OrbitHost.density) }
    }
  }

  /** The last activity's offset in px, taken back once the content is placed; -1 for none. */
  var restoreY = -1

  /** Scroll back to [restoreY] once the content has its frame; true when done. */
  fun restore(): Boolean {
    val content = getChildAt(0) ?: return false
    if (content.height <= 0) return false
    scrollTo(0, restoreY)
    restoreY = -1
    return true
  }

  override fun setFrame(x: Float, y: Float, w: Float, h: Float) {
    frame[0] = x; frame[1] = y; frame[2] = w; frame[3] = h
    applyFrame(frame)
  }

  override fun setLook(background: Int, borderColor: Int, border: OrbitSides, radius: Float, opacity: Float) =
    applyLook(background, borderColor, border, radius, opacity)

  override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
    setMeasuredDimension(frame[2].toInt(), frame[3].toInt())
  }

  override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
    for (i in 0 until childCount) {
      val child = getChildAt(i)
      frameOf(child)?.let { child.applyFrame(it) }
    }
  }
}

open class OrbitBox(context: Context) : ViewGroup(context), Framed {
  val frame = FloatArray(4)
  /** Backdrop blur, a Gaussian sigma in px; 0 for none. */
  var backdropSigma = 0f
  internal var appliedSigma = -1f
  /** The backdrop's render node (Android 12+), kept across frames. */
  internal var backdropNode: Any? = null
  /** `overflow-hidden`. */
  internal var clips = false
    private set

  /** Where this box and what it holds draw, in its own px (OrbitInk). */
  internal val ink = RectF()
  internal val childInk = RectF()
  internal var inkBounded = true
  internal var inkDirty = true

  init {
    // CSS's overflow is visible: a child, and the shadow its parent draws for
    // it, may reach past this box. `overflow-hidden` clips (setClip), and so
    // does a box whose children all draw inside their own box (OrbitInk).
    clipChildren = false
    clipToPadding = false
  }

  /**
   * `overflow-hidden`. `clipChildren` alone clips each child to its own
   * bounds, not to this box: a child larger than the box, or moved by a
   * transform, would still draw past it. The outline clips to this box.
   */
  fun setClip(clip: Boolean) {
    if (clip == clips) return
    clips = clip
    if (clip) clipToOwnBox() else clipToOutline = false
    OrbitInk.changed(this)
  }

  override fun onViewAdded(child: View) {
    super.onViewAdded(child)
    OrbitInk.changed(this)
  }

  override fun onViewRemoved(child: View) {
    super.onViewRemoved(child)
    OrbitInk.changed(this)
  }

  override fun drawChild(canvas: Canvas, child: View, drawingTime: Long): Boolean {
    OrbitEffects.drawShadow(canvas, child)
    return super.drawChild(canvas, child, drawingTime)
  }

  override fun draw(canvas: Canvas) {
    if (backdropSigma > 0f) OrbitEffects.drawBackdrop(this, canvas)
    super.draw(canvas)
  }

  override fun dispatchDraw(canvas: Canvas) {
    // The root works the ink out before each frame (OrbitRoot), and again
    // here for a change made between that pass and its drawing.
    if (this is OrbitRoot) OrbitInk.refresh(this)
    super.dispatchDraw(canvas)
  }

  override fun setFrame(x: Float, y: Float, w: Float, h: Float) {
    frame[0] = x; frame[1] = y; frame[2] = w; frame[3] = h
    applyFrame(frame)
  }

  override fun setLook(background: Int, borderColor: Int, border: OrbitSides, radius: Float, opacity: Float) {
    applyLook(background, borderColor, border, radius, opacity)
    if (clips) invalidateOutline()
  }

  override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
    setMeasuredDimension(frame[2].toInt(), frame[3].toInt())
  }

  // Children keep the frames orbit-host gave them.
  override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
    for (i in 0 until childCount) {
      val child = getChildAt(i)
      val f = frameOf(child) ?: continue
      child.applyFrame(f)
    }
  }
}

/** The surface root: fills the activity and turns touches into JS events. */
/**
 * The surface root: fills the activity and turns touches into JS events.
 *
 * Apps run edge to edge (React Native's default), so the window does not
 * shrink for the system bars or the keyboard. The root lays orbit's tree out
 * in the safe area instead — inside the status bar, the navigation bar, the
 * display cutout and the keyboard — and reports that area as the viewport.
 */
class OrbitRoot(context: Context) : OrbitBox(context) {
  private val insets = IntArray(4)
  private var reported = Pair(-1f, -1f)

  /** The safe area; orbit-host's root view is mounted in it. */
  val content = OrbitBox(context)

  init {
    addView(content)
    // Before each frame: whether each box can clip its children (OrbitInk).
    viewTreeObserver.addOnPreDrawListener {
      OrbitInk.refresh(this)
      true
    }
    setOnApplyWindowInsetsListener { _, windowInsets ->
      if (android.os.Build.VERSION.SDK_INT >= 30) {
        val types = android.view.WindowInsets.Type.systemBars() or
          android.view.WindowInsets.Type.displayCutout() or
          android.view.WindowInsets.Type.ime()
        val i = windowInsets.getInsets(types)
        insets[0] = i.left; insets[1] = i.top; insets[2] = i.right; insets[3] = i.bottom
      } else {
        @Suppress("DEPRECATION")
        run {
          insets[0] = windowInsets.systemWindowInsetLeft
          insets[1] = windowInsets.systemWindowInsetTop
          insets[2] = windowInsets.systemWindowInsetRight
          insets[3] = windowInsets.systemWindowInsetBottom
        }
      }
      requestLayout()
      windowInsets
    }
  }

  override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
    setMeasuredDimension(MeasureSpec.getSize(widthMeasureSpec), MeasureSpec.getSize(heightMeasureSpec))
  }

  override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
    val w = (r - l) - insets[0] - insets[2]
    val h = (b - t) - insets[1] - insets[3]
    content.frame[0] = insets[0].toFloat(); content.frame[1] = insets[1].toFloat()
    content.frame[2] = w.toFloat(); content.frame[3] = h.toFloat()
    content.layout(insets[0], insets[1], insets[0] + w, insets[1] + h)
    val d = OrbitHost.density
    val viewport = Pair(w / d, h / d)
    if (viewport != reported && w > 0 && h > 0) {
      reported = viewport
      OrbitHost.reportViewport(viewport.first, viewport.second)
    }
  }

  /** A view claimed the gesture under way: the views below no longer get it. */
  private var claimed = false

  /**
   * Every touch goes to orbit-host's gesture recognizer first, on this
   * thread: the press feedback starts here, whatever JS is doing. When a view
   * claims the gesture (a pan across a scroll view), the views below get a
   * cancel and nothing more until the finger lifts.
   */
  override fun dispatchTouchEvent(event: MotionEvent): Boolean {
    val action = when (event.actionMasked) {
      MotionEvent.ACTION_DOWN -> 0
      MotionEvent.ACTION_MOVE -> 1
      MotionEvent.ACTION_UP -> 2
      MotionEvent.ACTION_CANCEL -> 3
      else -> -1
    }
    if (action == 0) claimed = false
    if (action >= 0) {
      val d = OrbitHost.density
      val hit = if (action == 0) OrbitHost.hitTest(this, event.x, event.y) ?: 0 else 0
      // In the safe area's coordinates, as JS lays out.
      val commands = OrbitHost.nativeTouch(action, (event.x - insets[0]) / d, (event.y - insets[1]) / d, System.nanoTime(), hit)
      if (OrbitPress.apply(this, commands) && !claimed) {
        claimed = true
        val cancel = MotionEvent.obtain(event)
        cancel.action = MotionEvent.ACTION_CANCEL
        super.dispatchTouchEvent(cancel)
        cancel.recycle()
      }
    }
    if (!claimed) super.dispatchTouchEvent(event)
    if (action == 2 || action == 3) claimed = false
    return true
  }
}

/**
 * CSS's line box: every line exactly `height` px tall, the glyphs centred in
 * it — the leading split half above, half below — so a text is as tall as on
 * the web, whatever the font's own metrics.
 */
private class CssLineHeight(private val height: Int) : LineHeightSpan {
  override fun chooseHeight(text: CharSequence, start: Int, end: Int, spanstartv: Int, lineHeight: Int, fm: Paint.FontMetricsInt) {
    val extra = height - (fm.descent - fm.ascent)
    val above = extra / 2
    fm.ascent -= above
    fm.descent += extra - above
    fm.top = fm.ascent
    fm.bottom = fm.descent
  }
}

/**
 * Attributed text decoded from orbit-host's encoding; measured and drawn alike.
 *
 * Most texts have one style and fit on one line. Those are measured with the
 * paint and drawn with `drawText`, where a StaticLayout used to be built twice
 * (to measure, then to draw): ~0.3 ms a text on the Redmi Note 11, most of a
 * small commit's layout (story 04-04). They land where the StaticLayout put
 * them: same paint, same CSS line box, same alignment arithmetic as
 * `Layout.draw`. Anything else (several styles, a line break, a right-to-left
 * character, a line that wraps) still goes through a StaticLayout.
 */
class OrbitText private constructor(
  private val align: Layout.Alignment,
  private val paint: TextPaint,
  /** The CSS line height in px; 0: the font's own. */
  private val lineHeightPx: Int,
  /** The whole text when it has one style, which `paint` then carries. */
  private val plain: String?,
  /** One sp in px when decoded: the user's font size the paint follows. */
  private val scale: Float,
  /** The largest run's font size in px. */
  internal val largest: Float,
  private val attributed: () -> CharSequence,
) {
  val text: CharSequence by lazy(LazyThreadSafetyMode.NONE) { attributed() }

  /** One style, one line, left to right: the paint alone can measure and draw it. */
  internal val simple: Boolean by lazy(LazyThreadSafetyMode.NONE) {
    plain != null && oneLine(plain)
  }

  /** The line's width without its trailing whitespace, as `Layout.getLineWidth` gives it. */
  private val plainWidth: Float by lazy(LazyThreadSafetyMode.NONE) {
    val line = plain!!
    paint.measureText(line, 0, line.trimEnd().length)
  }

  internal val metrics: Paint.FontMetricsInt by lazy(LazyThreadSafetyMode.NONE) { paint.fontMetricsInt }

  /** The CSS line height when the text has one (CssLineHeight is only set on a non-empty text). */
  private val cssLine: Boolean get() = lineHeightPx > 0 && !plain.isNullOrEmpty()

  /** Whether `drawLine` can draw it in a box this wide. */
  fun oneLineAt(widthPx: Int): Boolean = simple && plainWidth <= widthPx

  fun layout(widthPx: Int): StaticLayout =
    StaticLayout.Builder.obtain(text, 0, text.length, paint, widthPx.coerceAtLeast(1))
      .setAlignment(align)
      .setIncludePad(false)
      .build()

  /** A line's height, for a text `drawLine` can draw. */
  private val lineHeight: Int
    get() = if (cssLine) lineHeightPx else metrics.descent - metrics.ascent

  /**
   * The text's break opportunities (UAX #14, as CSS breaks lines): each
   * segment's width without its trailing whitespace, and with it.
   */
  private val segments: List<Pair<Float, Float>> by lazy(LazyThreadSafetyMode.NONE) {
    val string = plain ?: text.toString()
    val breaks = lineBreaks.get()!!
    breaks.setText(string)
    // One style: the advances of every character in one call, summed per
    // segment, where measuring each segment twice was most of a text's
    // measure (story 04-04).
    val advances = plain?.let { FloatArray(it.length).also { widths -> paint.getTextWidths(it, widths) } }
    val out = ArrayList<Pair<Float, Float>>()
    var start = breaks.first()
    var end = breaks.next()
    while (end != BreakIterator.DONE) {
      var trimmed = end
      while (trimmed > start && string[trimmed - 1].isWhitespace()) trimmed--
      out += if (advances != null) {
        var ink = 0f
        for (i in start until trimmed) ink += advances[i]
        var advance = ink
        for (i in trimmed until end) advance += advances[i]
        Pair(ink, advance)
      } else {
        Pair(Layout.getDesiredWidth(text, start, trimmed, paint), Layout.getDesiredWidth(text, start, end, paint))
      }
      start = end
      end = breaks.next()
    }
    out
  }

  /** CSS min-content: the widest word; a text is never laid out narrower. */
  private val minContentWidth: Float by lazy(LazyThreadSafetyMode.NONE) {
    segments.maxOfOrNull { it.first } ?: 0f
  }

  fun measure(maxWidthPx: Int): Pair<Float, Float> {
    if (oneLineAt(maxWidthPx)) return Pair(ceil(plainWidth), lineHeight.toFloat())
    val minWidth = ceil(minContentWidth).toInt()
    if (simple && maxWidthPx <= minWidth) {
      // Min-content, which flexbox asks of every text that may shrink: the
      // words broken greedily at the widest one's width, as a StaticLayout
      // would, without building it (story 04-04).
      var lines = 1
      var line = 0f
      for ((ink, advance) in segments) {
        if (line > 0f && line + ink > minWidth) {
          lines++
          line = 0f
        }
        line += advance
      }
      return Pair(minWidth.toFloat(), (lines * lineHeight).toFloat())
    }
    val desired = ceil(Layout.getDesiredWidth(text, paint)).toInt()
    val laid = layout(maxOf(minOf(desired, maxWidthPx), minWidth))
    var width = 0f
    for (i in 0 until laid.lineCount) width = maxOf(width, laid.getLineWidth(i))
    return Pair(ceil(width), laid.height.toFloat())
  }

  /** Draws a text `oneLineAt(widthPx)` where a StaticLayout `widthPx` wide draws it. */
  fun drawLine(canvas: Canvas, widthPx: Int) {
    val line = plain ?: return
    // CssLineHeight: the leading split above and below the glyphs; the line's top is 0.
    val ascent = if (cssLine) {
      val extra = lineHeightPx - (metrics.descent - metrics.ascent)
      metrics.ascent - extra / 2
    } else {
      metrics.ascent
    }
    // Layout.draw: the line's extent in whole px, centred on an even width.
    val extent = plainWidth.toInt()
    val x = when (align) {
      Layout.Alignment.ALIGN_CENTER -> (widthPx - (extent and 1.inv())) shr 1
      Layout.Alignment.ALIGN_OPPOSITE -> widthPx - extent
      else -> 0
    }
    canvas.drawText(line, x.toFloat(), -ascent.toFloat(), paint)
  }

  companion object {
    private val lineBreaks = object : ThreadLocal<BreakIterator>() {
      override fun initialValue(): BreakIterator = BreakIterator.getLineInstance()
    }

    /**
     * Texts measured on the JS thread, by their bytes, until a commit hands
     * them to their view. Decoded again there, each was measured again in its
     * first draw: recording a frame of 200 new texts took 18 ms of the UI
     * thread, 13 ms without (Redmi Note 11, story 04-04). `take` removes a text for the UI thread alone, and the lock
     * keeps the JS thread from measuring one the UI thread holds.
     */
    private val measured = bounded(512)

    /**
     * Texts the UI thread was handed, by their bytes. orbit-host measures a
     * text it has measured before from its own cache, without the JS thread:
     * that text comes back from here, already measured too. Shared by views
     * that show the same bytes, on the UI thread only.
     */
    private val shown = bounded(1024)

    private fun bounded(size: Int) = object : LinkedHashMap<ByteBuffer, OrbitText>(16, 0.75f, true) {
      override fun removeEldestEntry(eldest: MutableMap.MutableEntry<ByteBuffer, OrbitText>) = this.size > size
    }

    /** No line break and no right-to-left character: one line, laid out left to right. */
    private fun oneLine(text: String): Boolean {
      var i = 0
      while (i < text.length) {
        val c = text[i]
        if (c == '\n') return false
        // Below U+0590 (Hebrew), no character is right to left.
        if (c.code >= 0x0590) {
          val cp = text.codePointAt(i)
          when (Character.getDirectionality(cp)) {
            Character.DIRECTIONALITY_RIGHT_TO_LEFT,
            Character.DIRECTIONALITY_RIGHT_TO_LEFT_ARABIC,
            Character.DIRECTIONALITY_RIGHT_TO_LEFT_EMBEDDING,
            Character.DIRECTIONALITY_RIGHT_TO_LEFT_OVERRIDE,
            Character.DIRECTIONALITY_RIGHT_TO_LEFT_ISOLATE -> return false
          }
          i += Character.charCount(cp)
        } else {
          i++
        }
      }
      return true
    }

    private fun spScale(metrics: DisplayMetrics) =
      TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, 1f, metrics)

    /** On the JS thread: `block` measures the text these bytes encode, kept for `take`. */
    fun <T> measuring(bytes: ByteArray, metrics: DisplayMetrics, block: (OrbitText) -> T): T =
      synchronized(measured) {
        val key = ByteBuffer.wrap(bytes)
        val text = measured[key]?.takeIf { it.scale == spScale(metrics) }
          ?: decode(bytes, metrics).also { measured[key] = it }
        val size = block(text)
        // What drawLine reads besides the width: not the UI thread's to fetch.
        if (text.simple) text.metrics
        size
      }

    /** On the UI thread: the text measured for these bytes, else one shown before, else a new one. */
    fun take(bytes: ByteArray, metrics: DisplayMetrics): OrbitText {
      val key = ByteBuffer.wrap(bytes)
      val scale = spScale(metrics)
      val text = synchronized(measured) { measured.remove(key) }?.takeIf { it.scale == scale }
        ?: shown[key]?.takeIf { it.scale == scale }
        ?: decode(bytes, metrics)
      shown[key] = text
      return text
    }

    /**
     * Sizes and line heights are CSS px, drawn as sp: they follow the user's
     * font size (Android 14+ scales large text less), as React Native's Text.
     */
    fun decode(bytes: ByteArray, metrics: DisplayMetrics): OrbitText {
      val sp = { value: Float -> TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, value, metrics) }
      val buf = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
      val align = when (buf.get().toInt()) {
        1 -> Layout.Alignment.ALIGN_CENTER
        2 -> Layout.Alignment.ALIGN_OPPOSITE
        else -> Layout.Alignment.ALIGN_NORMAL
      }
      val lineHeight = buf.float
      val runs = buf.int
      // family: the app's own (OrbitFonts) or a system one; empty: the default.
      class Run(val color: Int, val size: Float, val flags: Int, val family: String, val letterSpacing: Float, val text: String)
      val string = {
        val raw = ByteArray(buf.int)
        buf.get(raw)
        String(raw, Charsets.UTF_8)
      }
      val all = List(runs) {
        val color = buf.int; val size = buf.float; val flags = buf.int
        val family = string()
        Run(color, size, flags, family, buf.float, string())
      }
      val paint = TextPaint(TextPaint.ANTI_ALIAS_FLAG)
      all.firstOrNull()?.let {
        // The size the span sets: whole px.
        paint.textSize = sp(it.size).toInt().toFloat()
        paint.color = it.color
        paint.letterSpacing = em(sp(it.letterSpacing), paint.textSize)
      }
      val lineHeightPx = if (lineHeight > 0f) Math.round(sp(lineHeight)) else 0
      // The typeface a run's span sets; null: the paint's default.
      fun typeface(run: Run): Typeface? {
        val italic = run.flags and 2 != 0
        val weight = run.flags shr 4
        if (run.family.isNotEmpty()) {
          val w = if (weight > 0) weight else if (run.flags and 1 != 0) 700 else 400
          return OrbitFonts.typeface(run.family, w, italic)
        }
        return if (Build.VERSION.SDK_INT >= 28 && weight > 0) {
          // The exact weight (font-medium is 500), as the web draws it.
          if (weight != 400 || italic) Typeface.create(Typeface.DEFAULT, weight, italic) else null
        } else {
          null
        }
      }
      // A bold or italic run without an exact weight (or before API 28) goes
      // through StyleSpan, which can fake either: left to the StaticLayout path.
      // A run of a named family has its typeface at its weight and style.
      val styled = { run: Run ->
        run.family.isEmpty() && !(Build.VERSION.SDK_INT >= 28 && run.flags shr 4 > 0) && run.flags and 3 != 0
      }
      // One style throughout: a template's interpolations ("Row ${i}") arrive
      // as runs of the same style, one a piece.
      val first = all.firstOrNull()
      val plain = first?.takeIf { run ->
        !styled(run) && all.all { it.color == run.color && it.size == run.size && it.flags == run.flags && it.family == run.family && it.letterSpacing == run.letterSpacing }
      }?.let { run ->
        typeface(run)?.let { paint.typeface = it }
        if (all.size == 1) run.text else all.joinToString("") { it.text }
      }
      return OrbitText(align, paint, lineHeightPx, plain, sp(1f), sp(all.maxOfOrNull { it.size } ?: 0f)) {
        val out = SpannableStringBuilder()
        for (run in all) {
          val start = out.length
          out.append(run.text)
          val end = out.length
          out.setSpan(AbsoluteSizeSpan(sp(run.size).toInt()), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
          out.setSpan(ForegroundColorSpan(run.color), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
          // Every run that differs from the paint's (the first run's), a
          // run without spacing included: the paint's own would apply.
          if (run.letterSpacing != first?.letterSpacing) {
            val em = em(sp(run.letterSpacing), sp(run.size).toInt().toFloat())
            out.setSpan(LetterSpacing(em), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
          }
          val italic = run.flags and 2 != 0
          if (!styled(run)) {
            typeface(run)?.let { out.setSpan(OrbitTypeface(it), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE) }
          } else {
            val style = (if (run.flags and 1 != 0) Typeface.BOLD else 0) or (if (italic) Typeface.ITALIC else 0)
            if (style != 0) out.setSpan(StyleSpan(style), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
          }
        }
        if (lineHeightPx > 0 && out.isNotEmpty()) {
          out.setSpan(CssLineHeight(lineHeightPx), 0, out.length, Spanned.SPAN_INCLUSIVE_INCLUSIVE)
        }
        out
      }
    }
  }
}

/**
 * CSS letter spacing, in px of the screen (`sp`, scaled to the user's font size
 * as the text is), in em of the size the paint draws at, as
 * `Paint.letterSpacing` takes it.
 */
internal fun em(spacingPx: Float, textSizePx: Float): Float =
  if (textSizePx > 0f) spacingPx / textSizePx else 0f

private class LetterSpacing(private val em: Float) : android.text.style.MetricAffectingSpan() {
  override fun updateMeasureState(textPaint: TextPaint) {
    textPaint.letterSpacing = em
  }

  override fun updateDrawState(textPaint: TextPaint) {
    textPaint.letterSpacing = em
  }
}

class OrbitTextView(context: Context) : View(context), Framed {
  val frame = FloatArray(4)
  private var text: OrbitText? = null

  /** Border and padding, px: left, top, right, bottom. The text is laid out inside them. */
  private var insets = FloatArray(4)

  /**
   * Built when first drawn, and only for a text `drawLine` cannot draw. A
   * commit sets a new text before its frame: laid out then, it was laid out
   * at the old width, often 0 (one glyph a line), then again (story 04-04).
   */
  private var laid: StaticLayout? = null

  fun setText(value: OrbitText?, insets: FloatArray) {
    text = value
    this.insets = insets
    laid = null
    invalidate()
    OrbitInk.changed(this)
  }

  override fun setFrame(x: Float, y: Float, w: Float, h: Float) {
    val widthChanged = w != frame[2]
    frame[0] = x; frame[1] = y; frame[2] = w; frame[3] = h
    applyFrame(frame)
    if (widthChanged) laid = null
    invalidate()
  }

  private fun textWidth() = ceil(max(frame[2] - insets[0] - insets[2], 0f)).toInt()

  /**
   * How far the glyphs may reach past the box, in px (OrbitInk): half an em
   * for accents, descenders and italics, plus lines wider or taller than the
   * room inside its insets.
   */
  internal fun inkOverflow(): Float {
    val text = text ?: return 0f
    val width = textWidth()
    val height = frame[3] - insets[1] - insets[3]
    val margin = text.largest / 2f
    if (text.oneLineAt(width)) {
      val m = text.metrics
      return margin + max(m.descent - m.ascent - height, 0f)
    }
    // Laid out now rather than when first drawn: the same layout, once.
    val laid = laid ?: text.layout(width).also { laid = it }
    var over = max(laid.height - height, 0f)
    for (i in 0 until laid.lineCount) {
      over = max(over, max(-laid.getLineLeft(i), laid.getLineRight(i) - width))
    }
    return margin + over
  }

  override fun setLook(background: Int, borderColor: Int, border: OrbitSides, radius: Float, opacity: Float) =
    applyLook(background, borderColor, border, radius, opacity)

  override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
    setMeasuredDimension(frame[2].toInt(), frame[3].toInt())
  }

  override fun onDraw(canvas: Canvas) {
    val text = text ?: return
    val width = textWidth()
    canvas.translate(insets[0], insets[1])
    if (text.oneLineAt(width)) {
      text.drawLine(canvas, width)
      return
    }
    val laid = laid ?: text.layout(width).also { laid = it }
    laid.draw(canvas)
  }
}


/**
 * A run's typeface, on every API level: TypefaceSpan takes a Typeface only
 * from API 28, and the app's own families (OrbitFonts) exist below it.
 */
private class OrbitTypeface(private val typeface: Typeface) : MetricAffectingSpan() {
  override fun updateDrawState(paint: TextPaint) {
    paint.typeface = typeface
  }

  override fun updateMeasureState(paint: TextPaint) {
    paint.typeface = typeface
  }
}
