package com.c9up.orbit

import android.graphics.Canvas
import android.graphics.ColorFilter
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PixelFormat
import android.graphics.Rect
import android.graphics.RectF
import android.graphics.Shader
import android.graphics.drawable.Drawable
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sin

/**
 * A CSS linear gradient as orbit-host sends it: CSS's angle (0 up, clockwise,
 * degrees), or a corner (`to bottom right` is 1, 1) whose angle depends on
 * the box, and stops already placed between 0 and 1.
 */
class OrbitGradient(
  val angle: Float,
  val cornerX: Int,
  val cornerY: Int,
  val colors: IntArray,
  val offsets: FloatArray,
)

/**
 * Where CSS's gradient line runs in a `w` x `h` box: start x, y, end x, y.
 * The line goes through the centre, along the angle, and is long enough that
 * the corners on either side take its first and last colours. For a corner,
 * it is perpendicular to the diagonal between the two other corners.
 */
fun gradientLine(gradient: OrbitGradient, w: Float, h: Float): FloatArray {
  var dx: Float
  var dy: Float
  if (gradient.cornerX != 0 && gradient.cornerY != 0) {
    dx = gradient.cornerX * h
    dy = gradient.cornerY * w
    val length = hypot(dx, dy)
    if (length == 0f) { dx = 0f; dy = 1f } else { dx /= length; dy /= length }
  } else {
    val radians = Math.toRadians(gradient.angle.toDouble())
    dx = sin(radians).toFloat()
    dy = -cos(radians).toFloat()
  }
  val half = (abs(w * dx) + abs(h * dy)) / 2f
  val cx = w / 2f
  val cy = h / 2f
  return floatArrayOf(cx - dx * half, cy - dy * half, cx + dx * half, cy + dy * half)
}

/** A border's width on each side, in px. */
class OrbitSides(val top: Float, val right: Float, val bottom: Float, val left: Float) {
  val none = top <= 0f && right <= 0f && bottom <= 0f && left <= 0f
  val uniform = top == right && right == bottom && bottom == left

  /** Whole pixels, a thin side kept: what a GradientDrawable's stroke gets too. */
  fun ceiled() = OrbitSides(ceil(top), ceil(right), ceil(bottom), ceil(left))
}

/**
 * The corners inside a border, as CSS shapes them: the outer radius less the
 * width of the side it meets, so an ellipse where two sides differ. x and y of
 * the top left, top right, bottom right and bottom left, as Path takes them.
 */
fun innerCorners(radius: Float, border: OrbitSides): FloatArray {
  val top = max(radius - border.top, 0f)
  val right = max(radius - border.right, 0f)
  val bottom = max(radius - border.bottom, 0f)
  val left = max(radius - border.left, 0f)
  return floatArrayOf(left, top, right, top, right, bottom, left, bottom)
}

/** The area a border fills: the rounded box, less the box inside its sides. */
fun setBorderPath(path: Path, l: Float, t: Float, r: Float, b: Float, radius: Float, border: OrbitSides) {
  val outer = min(radius, min(r - l, b - t) / 2f)
  path.rewind()
  path.fillType = Path.FillType.EVEN_ODD
  path.addRoundRect(l, t, r, b, outer, outer, Path.Direction.CW)
  val il = l + border.left
  val it = t + border.top
  val ir = r - border.right
  val ib = b - border.bottom
  // Sides that meet leave nothing inside: the border fills the whole box.
  if (il < ir && it < ib) path.addRoundRect(il, it, ir, ib, innerCorners(outer, border), Path.Direction.CW)
}

/**
 * A box's background, as CSS paints it: the background colour, the gradient
 * over it, the border over both, all within the rounded corners. Used in
 * place of a GradientDrawable when the box has a gradient, or a border that
 * is not the same on its four sides.
 */
class OrbitBackground(
  private val fill: Int,
  private val borderColor: Int,
  private val border: OrbitSides,
  private val radius: Float,
  private val gradient: OrbitGradient?,
) : Drawable() {
  private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = fill }
  private val gradientPaint = Paint(Paint.ANTI_ALIAS_FLAG)
  private val borderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = borderColor }
  private val drawnBorder = border.ceiled()
  private val borderPath = Path()
  private val box = RectF()
  private val shaded = Rect()
  private var alphaByte = 255

  override fun draw(canvas: Canvas) {
    val b = bounds
    if (b.isEmpty) return
    box.set(b)
    val r = min(radius, min(box.width(), box.height()) / 2f)
    if (fill ushr 24 != 0) canvas.drawRoundRect(box, r, r, fillPaint)
    if (gradient != null && shaded != b) {
      // The gradient is sized to the padding box, inside the border (CSS's
      // background-origin), and painted under the border too.
      val w = max(box.width() - border.left - border.right, 0f)
      val h = max(box.height() - border.top - border.bottom, 0f)
      val line = gradientLine(gradient, w, h)
      val x = box.left + border.left
      val y = box.top + border.top
      gradientPaint.shader = LinearGradient(
        x + line[0], y + line[1], x + line[2], y + line[3],
        gradient.colors, gradient.offsets, Shader.TileMode.CLAMP,
      )
      shaded.set(b)
    }
    if (gradient != null) canvas.drawRoundRect(box, r, r, gradientPaint)
    if (!border.none) {
      setBorderPath(borderPath, box.left, box.top, box.right, box.bottom, r, drawnBorder)
      canvas.drawPath(borderPath, borderPaint)
    }
  }

  override fun setAlpha(alpha: Int) {
    alphaByte = alpha
    // Scales each paint's own alpha, as a GradientDrawable does.
    fillPaint.alpha = (fill ushr 24) * alpha / 255
    borderPaint.alpha = (borderColor ushr 24) * alpha / 255
    gradientPaint.alpha = alpha
    invalidateSelf()
  }

  override fun getAlpha(): Int = alphaByte

  override fun setColorFilter(colorFilter: ColorFilter?) {
    for (p in listOf(fillPaint, gradientPaint, borderPaint)) p.colorFilter = colorFilter
    invalidateSelf()
  }

  @Deprecated("Deprecated in Java")
  override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
}
