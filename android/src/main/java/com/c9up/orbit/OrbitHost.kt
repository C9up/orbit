package com.c9up.orbit

import android.app.Activity
import android.content.res.Resources
import android.os.Handler
import android.os.Looper
import android.os.Message
import android.util.DisplayMetrics
import android.view.Choreographer
import android.view.View
import android.view.ViewGroup
import com.c9up.orbit.modules.OrbitModules
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ConcurrentLinkedQueue

/**
 * The platform side of orbit's Rust host. orbit-host (Rust) owns the
 * tree, the layout and the diff; this object only applies its mount operations
 * to real Android views on the UI thread, measures text for its layout, and
 * hands touches back to JS. Op codes match rust/orbit-host/src/lib.rs.
 */
object OrbitHost {
  private const val OP_CREATE = 1
  private const val OP_DELETE = 2
  private const val OP_CHILDREN = 3
  private const val OP_FRAME = 4
  private const val OP_VIEW_STYLE = 5
  private const val OP_TEXT = 6
  private const val OP_ROOT = 7
  private const val OP_INPUT = 8
  private const val OP_IMAGE = 9
  private const val OP_VECTOR = 11
  private const val OP_EFFECTS = 10
  private const val OP_GRADIENT = 12

  @JvmStatic external fun nativeInit()

  @JvmStatic external fun nativeDispatch(tag: Int, type: String, x: Float, y: Float)

  @JvmStatic external fun nativeDispatchText(tag: Int, type: String, text: String)

  @JvmStatic external fun nativeViewport(width: Float, height: Float)

  /** A touch for orbit-host's gesture recognizer (action 0 down, 1 move, 2 up, 3 cancel; dp). */
  @JvmStatic external fun nativeTouch(action: Int, x: Float, y: Float, nowNs: Long, hit: Int): ByteArray

  @JvmStatic external fun nativeGestureTick(nowNs: Long): ByteArray

  fun viewOf(tag: Int): View? = views[tag]

  /** The safe area changed (bars, cutout, keyboard): JS lays out again, now or once it listens. */
  fun reportViewport(width: Float, height: Float) = nativeViewport(width, height)

  @JvmStatic external fun nativeTick(nowNs: Long, scrollTags: IntArray, scrollY: FloatArray): ByteArray

  @JvmStatic external fun nativeMotionSet(tag: Int, value: Double)

  /** Values fed from native code for the next vsync, by motion value tag: the latest wins. */
  private val fed = ConcurrentHashMap<Int, Double>()

  /**
   * Set the motion value `tag` at the next vsync, from any thread, without
   * JS: what a native source (a sensor, @c9up/orbit-sensors) drives a view
   * with. Called by name, so keep its name and signature.
   */
  @JvmStatic
  fun motionFeed(tag: Int, value: Double) {
    fed[tag] = value
  }

  private const val PROP_OPACITY = 0
  private const val PROP_TRANSLATE_X = 1
  private const val PROP_TRANSLATE_Y = 2
  private const val PROP_SCALE = 3
  private const val PROP_VISIBLE = 4

  /** Every vsync: orbit-host advances its animations; no JS involved. */
  private val frame = object : Choreographer.FrameCallback {
    override fun doFrame(frameTimeNanos: Long) {
      // Commits that arrived before this vsync go out in its frame: their
      // message would only run after the frame (story 04-03).
      applyPending()
      val tags = IntArray(scrolls.size) { scrolls[it].tag as Int }
      val ys = FloatArray(scrolls.size) { scrolls[it].scrollY / density }
      root?.let { OrbitPress.apply(it, nativeGestureTick(frameTimeNanos)) }
      if (fed.isNotEmpty()) {
        for (tag in fed.keys) fed.remove(tag)?.let { nativeMotionSet(tag, it) }
      }
      val out = nativeTick(frameTimeNanos, tags, ys)
      val buf = ByteBuffer.wrap(out, 1, out.size - 1).order(ByteOrder.LITTLE_ENDIAN)
      while (buf.remaining() >= 9) {
        val tag = buf.int
        val prop = buf.get().toInt()
        val value = buf.float
        val view = views[tag]
        if (view == null) {
          // Bound right after a commit whose views are not mounted yet: the
          // host sends a value once, so keep it for the view's creation.
          early.getOrPut(tag) { HashMap() }[prop] = value
          continue
        }
        // The host sends a bound value every tick, changed or not.
        if (!changes(view, prop, value)) continue
        // Where it was and where it goes: a glass over either redraws its backdrop.
        OrbitEffects.moving(view)
        applyMotion(view, prop, value)
        OrbitEffects.moving(view)
      }
      Choreographer.getInstance().postFrameCallback(this)
    }
  }

  /** A recreated activity's fields and scroll views take these back at creation, by tag. */
  private val keptInputs = HashMap<Int, OrbitInput.Kept>()
  private val keptScrolls = HashMap<Int, Int>()
  private val restoring = ArrayList<OrbitScroll>()

  /** Motion values that reached a view before its creation, by tag then prop. */
  private val early = HashMap<Int, HashMap<Int, Float>>()

  private fun changes(view: View, prop: Int, value: Float) = when (prop) {
    PROP_OPACITY -> view.alpha != value
    PROP_TRANSLATE_X -> view.translationX != value * density
    PROP_TRANSLATE_Y -> view.translationY != value * density
    PROP_SCALE -> view.scaleX != value || view.scaleY != value
    PROP_VISIBLE -> view.visibility != (if (value > 0.5f) View.VISIBLE else View.INVISIBLE)
    else -> true
  }

  private fun applyMotion(view: View, prop: Int, value: Float) {
    when (prop) {
      PROP_OPACITY -> view.alpha = value
      // A transform moves the view's ink in its parent (OrbitInk): marked only
      // when it changes, since a clamped scroll-linked value comes back each frame.
      PROP_TRANSLATE_X -> (value * density).let { if (view.translationX != it) { view.translationX = it; OrbitInk.moved(view) } }
      PROP_TRANSLATE_Y -> (value * density).let { if (view.translationY != it) { view.translationY = it; OrbitInk.moved(view) } }
      PROP_SCALE -> if (view.scaleX != value || view.scaleY != value) { view.scaleX = value; view.scaleY = value; OrbitInk.moved(view) }
      // Invisible keeps the layout (and a scroll view's offset) but is not
      // drawn and takes no touch: a covered screen.
      PROP_VISIBLE -> view.visibility = if (value > 0.5f) View.VISIBLE else View.INVISIBLE
    }
  }

  private val main = Handler(Looper.getMainLooper())

  /**
   * Runs `block` on the UI thread as an asynchronous message. An ordinary
   * message waits behind a sync barrier: any invalidation (a press ripple, a
   * running animation) puts one up until the next frame is drawn, so a commit
   * posted then reached the screen one frame late, ~9 ms at 90 Hz (story
   * 04-04). An asynchronous one runs before that frame's traversal, like input
   * does. Commits and scrolls stay in the order JS sent them: they all go
   * through here.
   */
  private fun onMain(block: () -> Unit) {
    val message = Message.obtain(main, block)
    message.isAsynchronous = true
    main.sendMessage(message)
  }
  private val views = HashMap<Int, View>()

  /** The scroll views among `views`: every vsync reads their offsets, without going through every view. */
  private val scrolls = ArrayList<OrbitScroll>()
  private var root: OrbitRoot? = null
  var density = 1f
    private set

  /**
   * The display metrics texts are measured and drawn with: density and the
   * user's font size. The application's, which Android updates in place when
   * the configuration changes, before it recreates the activity: React Native
   * starts the new activity's surface, and JS remounts and measures, before
   * `attach` runs. The last activity's metrics measured the first texts of
   * that remount at the old font size.
   */
  @Volatile
  private var resources: Resources = Resources.getSystem()
  val metrics: DisplayMetrics
    get() = resources.displayMetrics

  /**
   * The native library orbit's C++ is linked into: `appmodules` in a React
   * Native app (React Native has loaded it by then), the host's own library
   * on orbit's Hermes host, which loads it before JS runs.
   */
  @JvmStatic
  var library: String = "appmodules"

  /**
   * Bind orbit's C++ to this class, from a Java thread (the app's class
   * loader): before JS runs, on a host that can, or when an activity attaches.
   */
  @JvmStatic
  fun init() {
    try {
      nativeInit()
    } catch (_: UnsatisfiedLinkError) {
      System.loadLibrary(library)
      nativeInit()
    }
  }

  /** `animate`: tick animations into views on vsync (view host); the self-drawn host ticks them while drawing. */
  fun attach(activity: Activity, animate: Boolean = true): View {
    resources = activity.applicationContext.resources
    OrbitFonts.start(activity.applicationContext.assets)
    density = activity.resources.displayMetrics.density
    init()
    OrbitModules.attach(activity)
    // A recreated activity (font size, language, display size…) attaches
    // again: the last one's views die with it. JS asks the host to mount every
    // view again (`Root.remount`); images keep their bytes, by tag.
    // What the user typed and how far a list was scrolled live in those
    // views, not in the tree: carried over to the views of the same tags.
    keptInputs.clear()
    keptScrolls.clear()
    restoring.clear()
    for ((tag, old) in views) {
      when (old) {
        is OrbitInput -> keptInputs[tag] = old.keep()
        is OrbitScroll -> if (old.scrollY > 0) keptScrolls[tag] = old.scrollY
      }
    }
    views.clear()
    scrolls.clear()
    early.clear()
    val view = OrbitRoot(activity)
    root = view
    Choreographer.getInstance().removeFrameCallback(frame)
    if (animate) Choreographer.getInstance().postFrameCallback(frame)
    // Commits that came before any root waited for it: they reach its first frame.
    onMain(::applyPending)
    return view
  }

  /** Commits from the JS thread, in their order, until the UI thread applies them. */
  private val pending = ConcurrentLinkedQueue<ByteArray>()

  /** Called by the C++ module on the JS thread; applied on the UI thread. */
  @JvmStatic
  fun apply(ops: ByteArray) {
    pending.add(ops)
    onMain(::applyPending)
  }

  /**
   * Applies the commits that arrived, in order. The vsync callback also calls
   * it, before the frame's layout: a commit that arrived while the UI thread
   * was busy (the first one lands while the activity resumes) had its message
   * queued behind the vsync, and that frame went out without it (story 04-03).
   * Before `attach` there is nothing to apply them to: they wait for the root.
   * A host that starts JS with the process, before the activity, commits the
   * first screen then (story 07-01).
   */
  internal fun applyPending() {
    if (root == null) return
    while (true) {
      val ops = pending.poll() ?: return
      // A section for system traces (perfetto, atrace): what a commit costs on the UI thread.
      android.os.Trace.beginSection("orbit.apply")
      try {
        applyNow(ops)
        OrbitEffects.invalidateBackdrops()
      } finally {
        android.os.Trace.endSection()
      }
    }
  }

  /** Called by the C++ module on the JS thread: scroll a scroll view by `by` dp, or to its end. */
  @JvmStatic
  fun scroll(tag: Int, by: Float, toEnd: Boolean) {
    onMain {
      val view = views[tag] as? OrbitScroll ?: return@onMain
      if (toEnd) {
        val content = view.getChildAt(0)
        view.scrollTo(0, maxOf(0, (content?.bottom ?: 0) - view.height))
      } else {
        view.scrollBy(0, (by * density).toInt())
      }
    }
  }

  /** Called by the C++ module on the JS thread: an image node's bytes, kept in memory. */
  @JvmStatic
  fun imageBytes(tag: Int, bytes: ByteArray) = OrbitImages.put(tag, bytes)

  /** Text size in dp, packed as two float bit patterns (width high, height low). */
  @JvmStatic
  fun measureText(spans: ByteArray, maxWidth: Float): Long {
    // One read: the measure and its dp agree even if the configuration changes now.
    val metrics = metrics
    val density = metrics.density
    val maxPx = if (maxWidth.isInfinite() || maxWidth > 1e6f) Int.MAX_VALUE / 2 else (maxWidth * density).toInt()
    val (w, h) = OrbitText.measuring(spans, metrics) { it.measure(maxPx) }
    // The width in whole dp, rounded up: the layout rounds frames to whole dp,
    // and a text even a fraction narrower than it measured wraps and loses its
    // last word. The height stays exact — rounded up, every line of a
    // 19.25 dp line height grew by most of a dp against the web.
    val wBits = java.lang.Float.floatToRawIntBits(kotlin.math.ceil(w / density)).toLong()
    val hBits = java.lang.Float.floatToRawIntBits(h / density).toLong()
    return (wBits shl 32) or (hBits and 0xffffffffL)
  }

  private fun applyNow(ops: ByteArray) {
    val root = root ?: return
    val buf = ByteBuffer.wrap(ops).order(ByteOrder.LITTLE_ENDIAN)
    val context = root.context
    // Values bound before their view existed, set once the batch has given
    // the view its look: OP_LOOK sets the static opacity, which they override.
    val bound = ArrayList<Pair<View, HashMap<Int, Float>>>()
    while (buf.hasRemaining()) {
      val code = buf.get().toInt()
      val tag = buf.int
      when (code) {
        OP_CREATE -> {
          val view: View = when (buf.get().toInt()) {
            1 -> OrbitTextView(context)
            2 -> OrbitScroll(context)
            3 -> OrbitInput(context)
            4 -> OrbitImage(context)
            5 -> OrbitVector(context)
            else -> OrbitBox(context)
          }
          view.tag = tag
          views[tag] = view
          if (view is OrbitScroll) scrolls.add(view)
          keptInputs.remove(tag)?.let { (view as? OrbitInput)?.restore(it) }
          keptScrolls.remove(tag)?.let { y ->
            (view as? OrbitScroll)?.let { it.restoreY = y; restoring.add(it) }
          }
          early.remove(tag)?.let { bound.add(view to it) }
        }
        OP_DELETE -> {
          early.remove(tag)
          views.remove(tag)?.let {
            if (it is OrbitScroll) scrolls.remove(it)
            (it.parent as? ViewGroup)?.removeView(it)
          }
          OrbitImages.release(tag)
        }
        OP_CHILDREN -> {
          val parent = views[tag] as? ViewGroup
          val count = buf.int
          val wanted = ArrayList<View>(count)
          repeat(count) { views[buf.int]?.let(wanted::add) }
          if (parent != null) setChildren(parent, wanted)
        }
        OP_FRAME -> {
          val x = buf.float; val y = buf.float; val w = buf.float; val h = buf.float
          (views[tag] as? Framed)?.setFrame(x * density, y * density, w * density, h * density)
        }
        OP_GRADIENT -> {
          val angle = buf.float; val cornerX = buf.get().toInt(); val cornerY = buf.get().toInt()
          val count = buf.int
          val colors = IntArray(count); val offsets = FloatArray(count)
          for (i in 0 until count) { colors[i] = buf.int; offsets[i] = buf.float }
          // Stored only: the look op that follows draws it.
          views[tag]?.let { OrbitEffects.setGradient(it, if (count < 2) null else OrbitGradient(angle, cornerX, cornerY, colors, offsets)) }
        }
        OP_VIEW_STYLE -> {
          val background = buf.int; val borderColor = buf.int
          val border = OrbitSides(buf.float * density, buf.float * density, buf.float * density, buf.float * density)
          val radius = buf.float; val opacity = buf.float
          (views[tag] as? Framed)?.setLook(background, borderColor, border, radius * density, opacity)
        }
        OP_TEXT -> {
          // The insets of its box, then its runs: none for an empty text.
          val bytes = ByteArray(buf.int - 16)
          val insets = FloatArray(4) { buf.float * density }
          buf.get(bytes)
          val text = if (bytes.isEmpty()) null else OrbitText.take(bytes, metrics)
          (views[tag] as? OrbitTextView)?.setText(text, insets)
        }
        OP_INPUT -> {
          val bytes = ByteArray(buf.int)
          buf.get(bytes)
          (views[tag] as? OrbitInput)?.apply(String(bytes, Charsets.UTF_8), density)
        }
        OP_IMAGE -> {
          val bytes = ByteArray(buf.int)
          buf.get(bytes)
          (views[tag] as? OrbitImage)?.apply(String(bytes, Charsets.UTF_8))
        }
        OP_VECTOR -> {
          val bytes = ByteArray(buf.int)
          buf.get(bytes)
          (views[tag] as? OrbitVector)?.apply(bytes)
        }
        OP_EFFECTS -> {
          val dx = buf.float; val dy = buf.float; val blur = buf.float; val spread = buf.float
          val color = buf.int; val backdrop = buf.float; val clip = buf.get().toInt() != 0
          views[tag]?.let { view ->
            val shadow = if (color ushr 24 == 0) null else Shadow(dx * density, dy * density, blur * density, spread * density, color)
            OrbitEffects.apply(view, shadow, backdrop * density, clip)
          }
        }
        OP_ROOT -> views[tag]?.let { setChildren(root.content, listOf(it)) }
        else -> throw IllegalStateException("unknown op $code")
      }
    }
    for ((view, values) in bound) values.forEach { (prop, value) -> applyMotion(view, prop, value) }
    if (restoring.isNotEmpty()) restoring.removeAll { it.restore() }
  }

  /** Make `parent`'s children exactly `wanted`, moving only what is out of place. */
  private fun setChildren(parent: ViewGroup, wanted: List<View>) {
    for ((i, child) in wanted.withIndex()) {
      if (parent.getChildAt(i) === child) continue
      (child.parent as? ViewGroup)?.removeView(child)
      parent.addView(child, i)
    }
    while (parent.childCount > wanted.size) parent.removeViewAt(parent.childCount - 1)
  }

  /** The deepest host view under (x, y) in root pixels, as a tag. */
  fun hitTest(group: ViewGroup, x: Float, y: Float): Int? {
    for (i in group.childCount - 1 downTo 0) {
      val child = group.getChildAt(i)
      val left = child.left + child.translationX
      val top = child.top + child.translationY
      if (child.visibility == View.VISIBLE && x >= left && x < left + child.width && y >= top && y < top + child.height) {
        val inner = (child as? ViewGroup)?.let { hitTest(it, x - left + child.scrollX, y - top + child.scrollY) }
        return inner ?: (child.tag as? Int)
      }
    }
    return null
  }
}
