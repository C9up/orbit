package com.c9up.orbit

import android.graphics.RectF
import android.view.View

/**
 * Where each view draws, so that a box clips its children when the clip hides
 * nothing, and Android can then skip what is off screen.
 *
 * The RenderThread skips a child's whole display list only when the parent
 * clips its children (`clipChildren`: the child's render node clips to its
 * bounds, and is rejected when they are off screen). orbit's boxes do not
 * clip, since CSS's overflow is visible, so every card of a long list was
 * replayed each frame, on screen or not: 2.2 ms of RenderThread a frame for
 * 400 cards on a Redmi Note 11, where plain views with the same cards took
 * none (story 04-02).
 *
 * A box now clips its children when each child draws inside its own box,
 * its children, glyphs and the shadows it draws for them included: the clip
 * then hides nothing. A shadow is drawn by the parent, outside the child's
 * clip, so it counts in the parent's ink, not the child's.
 *
 * A change marks the boxes above it; the root works the marked ones out again
 * before the next frame draws (OrbitRoot), and leaves the others as they were.
 */
internal object OrbitInk {
  /** [view]'s ink may have changed: its size, place, transform, text, children or shadow. */
  fun changed(view: View) {
    // Up to the root each time: a box the last pass did not reach may still
    // be marked while its ancestors are not.
    var at: Any? = view
    while (at is View) {
      if (at is OrbitBox) at.inkDirty = true
      at = at.parent
    }
  }

  /**
   * [view] was moved or transformed: its ink in its own px is the same, only
   * its place in its parent changed. A scroll-linked motion does this every
   * frame, so the view and its children are not worked out again.
   */
  fun moved(view: View) {
    (view.parent as? View)?.let(::changed)
  }

  /** Works out [box]'s ink and clipping again where marked; false when its ink has no known bounds. */
  fun refresh(box: OrbitBox): Boolean {
    if (!box.inkDirty) return box.inkBounded
    box.inkDirty = false
    val w = box.width.toFloat()
    val h = box.height.toFloat()
    val ink = box.ink
    val child = box.childInk
    ink.set(0f, 0f, w, h)
    var bounded = true
    var clipHidesNothing = true
    for (i in 0 until box.childCount) {
      val c = box.getChildAt(i)
      if (!of(c, child)) {
        bounded = false
        clipHidesNothing = false
        continue
      }
      // The clip is the child's own box, in its own px, transform or not.
      if (child.left < 0f || child.top < 0f || child.right > c.width || child.bottom > c.height) {
        clipHidesNothing = false
      }
      place(c, child)
      ink.union(child)
      if (OrbitEffects.shadowInk(c, child)) {
        place(c, child)
        ink.union(child)
      }
    }
    val clip = box.clips || clipHidesNothing
    if (box.clipChildren != clip) box.clipChildren = clip
    // overflow-hidden: the outline clips everything to the box.
    if (box.clips) {
      ink.set(0f, 0f, w, h)
      bounded = true
    }
    box.inkBounded = bounded
    return bounded
  }

  /** [view]'s ink in its own px; false when it may draw anywhere. */
  private fun of(view: View, out: RectF): Boolean {
    val w = view.width.toFloat()
    val h = view.height.toFloat()
    return when (view) {
      is OrbitBox -> refresh(view).also { if (it) out.set(view.ink) }
      is OrbitTextView -> {
        val o = view.inkOverflow()
        out.set(-o, -o, w + o, h + o)
        true
      }
      // Clips itself (clipToOwnBox); its content is a box of its own.
      is OrbitScroll -> {
        (view.getChildAt(0) as? OrbitBox)?.let(::refresh)
        out.set(0f, 0f, w, h)
        true
      }
      // Each clips its drawing to its box (an EditText clips in TextView.onDraw).
      is OrbitImage, is OrbitVector, is OrbitInput -> {
        out.set(0f, 0f, w, h)
        true
      }
      else -> false
    }
  }

  /** From [c]'s px into its parent's: its transform, then its place. */
  private fun place(c: View, r: RectF) {
    val m = c.matrix
    if (!m.isIdentity) m.mapRect(r)
    r.offset(c.left.toFloat(), c.top.toFloat())
  }
}
