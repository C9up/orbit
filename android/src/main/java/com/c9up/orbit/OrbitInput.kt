package com.c9up.orbit

import android.content.Context
import android.graphics.Typeface
import android.text.Editable
import android.text.InputFilter
import android.text.InputType
import android.text.Spanned
import android.text.TextWatcher
import android.util.TypedValue
import android.view.Gravity
import android.view.KeyEvent
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import org.json.JSONObject
import kotlin.math.ceil

/** The most rows a field shows, as the host measures it (orbit-host's MAX_INPUT_ROWS). */
private const val MAX_ROWS = 1000

/**
 * A text field orbit-host lays out. The field owns its text while the user
 * types: each change goes to JS (`topChange`), and JS's value comes back only
 * with a newer `textVersion` — so typing never waits for JS and the caret
 * never jumps.
 */
class OrbitInput(context: Context) : EditText(context), Framed {
  val frame = FloatArray(4)
  private var appliedVersion = -1
  private var muted = false
  private var lastJson = ""
  private var keyboardRestartPosted = false

  init {
    // orbit-host sends a field's props before it attaches the field to its
    // parent, and TextView reads its layout params on every text change.
    layoutParams = ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
    background = null
    includeFontPadding = false
    // Its text scrolls inside it: clipped to its box, whatever its parent clips.
    clipToOwnBox()
    addTextChangedListener(object : TextWatcher {
      override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
      override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) = Unit
      override fun afterTextChanged(s: Editable?) {
        if (!muted) send("topChange")
      }
    })
    setOnFocusChangeListener { _, focused -> send(if (focused) "topFocus" else "topBlur") }
    // The keyboard's action (send, done) submits once. A hardware or emulated
    // Enter arrives as IME_NULL twice, key down then key up: only the down
    // submits. In a multi-line field Enter is a new line.
    setOnEditorActionListener { _, action, event ->
      val imeAction = action != EditorInfo.IME_NULL
      when {
        imeAction -> { send("topSubmit"); true }
        isMultiline() -> false
        event?.action == KeyEvent.ACTION_DOWN -> { send("topSubmit"); true }
        else -> true
      }
    }
  }

  private fun send(type: String) {
    val tag = tag as? Int ?: return
    OrbitHost.nativeDispatchText(tag, type, text?.toString() ?: "")
  }

  /** What the user typed, the caret and the focus, carried to a recreated activity's field. */
  class Kept(val text: String, val version: Int, val start: Int, val end: Int, val focused: Boolean)

  fun keep() = Kept(text?.toString() ?: "", appliedVersion, selectionStart, selectionEnd, hasFocus())

  /** Before its first payload: the payload's value is the one the old field had applied. */
  fun restore(kept: Kept) {
    appliedVersion = kept.version
    muted = true
    setValue(kept.text)
    muted = false
    // After the first payload, whose input type moves the caret, and once in
    // the window: the keyboard comes back with the focus.
    post {
      val length = text?.length ?: 0
      setSelection(kept.start.coerceIn(0, length), kept.end.coerceIn(0, length))
      if (kept.focused) requestFocus()
    }
  }

  private fun isMultiline() = inputType and InputType.TYPE_TEXT_FLAG_MULTI_LINE != 0

  /**
   * Apply orbit-host's INPUT payload (JSON); sizes in dp, the font size in sp.
   * Muted throughout: only what the user types is a change for JS, and Android
   * sets the field's text again by itself when its input type changes.
   */
  fun apply(json: String, density: Float) {
    if (json == lastJson) return
    lastJson = json
    muted = true
    try {
      applyProps(JSONObject(json), density)
    } finally {
      muted = false
    }
  }

  private fun applyProps(p: JSONObject, density: Float) {
    hint = p.optString("placeholder", "")
    if (p.has("placeholderColor")) setHintTextColor(p.getInt("placeholderColor"))
    if (p.has("color")) setTextColor(p.getInt("color"))
    // sp: the user's font size, as the texts measured by OrbitText.decode.
    setTextSize(TypedValue.COMPLEX_UNIT_SP, p.optDouble("fontSize", 14.0).toFloat())
    // CSS px scaled as the size is, in em of that size: as OrbitText measured it.
    letterSpacing = p.optDouble("letterSpacing", 0.0).toFloat().let {
      if (it == 0f) 0f else em(TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, it, resources.displayMetrics), textSize)
    }
    val weight = p.optString("fontWeight", "400")
    val bold = weight == "bold" || (weight.toIntOrNull() ?: 400) >= 600
    val italic = p.optString("fontStyle") == "italic"

    val multiline = p.optBoolean("multiline", false)
    var type = when (p.optString("keyboard", "text")) {
      "email" -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS
      "numeric" -> InputType.TYPE_CLASS_NUMBER
      "decimal" -> InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_FLAG_DECIMAL
      "phone" -> InputType.TYPE_CLASS_PHONE
      "url" -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
      else -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
    }
    if (p.optBoolean("secure", false)) type = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
    if (multiline) type = type or InputType.TYPE_TEXT_FLAG_MULTI_LINE
    if (inputType != type) inputType = type
    // The input type alone makes the field single- or multi-line. Not
    // `isSingleLine`: `setSingleLine` swaps the transformation method for
    // SingleLineTransformationMethod, which drops a password's masking and
    // shows it in clear.
    // After the type: a password type sets a monospace typeface, which HTML
    // does not.
    // The app's own family (OrbitFonts) at the field's weight, else the default.
    val family = p.optString("fontFamily")
    val own = if (family.isEmpty()) null else OrbitFonts.typeface(family, weight.toIntOrNull() ?: if (bold) 700 else 400, italic)
    if (own != null) {
      typeface = own
    } else {
      setTypeface(Typeface.DEFAULT, (if (bold) Typeface.BOLD else 0) or (if (italic) Typeface.ITALIC else 0))
    }
    val rows = p.optInt("rows", 1).coerceIn(1, MAX_ROWS)
    if (multiline) {
      minLines = rows
      gravity = Gravity.TOP or Gravity.START
    } else {
      gravity = Gravity.CENTER_VERTICAL or Gravity.START
      imeOptions = EditorInfo.IME_ACTION_SEND
    }
    val max = p.optInt("maxLength", 0)
    val readOnly = p.optBoolean("readOnly", false)
    filters = when {
      readOnly -> arrayOf(ReadOnly { muted })
      max > 0 -> arrayOf(MaxLength(max, ::restartKeyboard))
      else -> arrayOf()
    }
    // Focused all the same, so its text can be selected and copied.
    showSoftInputOnFocus = !readOnly
    val editable = p.optBoolean("editable", true)
    isEnabled = editable
    isFocusableInTouchMode = editable

    val pad = p.optJSONArray("padding")
    if (pad != null && pad.length() == 4) {
      val px = { i: Int -> ceil(pad.getDouble(i) * density).toInt() }
      setPadding(px(0), px(1), px(2), px(3))
    }

    val version = p.optInt("textVersion", 0)
    val next = p.optString("text", "")
    if (version > appliedVersion) {
      appliedVersion = version
      if (next != text?.toString()) setValue(next)
    }
  }

  /**
   * The value the app sets, kept whole as HTML keeps a value set by script:
   * `maxlength` limits what the user types, so the length filter is left out
   * while the value goes in. The caret goes to the end of the text the field
   * holds — never past it, which Android refuses with an exception.
   */
  private fun setValue(value: String) {
    val kept = filters
    filters = arrayOf()
    try {
      setText(value)
    } finally {
      filters = kept
    }
    setSelection(text?.length ?: 0)
  }

  /**
   * After `maxlength` refused part of an edit. A keyboard that composes the
   * current word (SwiftKey, Gboard) keeps its own copy of it: it asked for
   * "Bx", the field kept "B", and since the caret and the composing region did
   * not move, Android tells it nothing. It would go on composing "Bxy", and its
   * next deletions would only remove letters the field never had. Restarting
   * the input makes it read the field's text again. Once the edit is over:
   * the keyboard is in the middle of its batch.
   */
  private fun restartKeyboard() {
    if (keyboardRestartPosted) return
    keyboardRestartPosted = true
    post {
      keyboardRestartPosted = false
      val keyboard = context.getSystemService(InputMethodManager::class.java)
      if (keyboard != null && keyboard.isActive(this)) keyboard.restartInput(this)
    }
  }

  override fun setFrame(x: Float, y: Float, w: Float, h: Float) {
    frame[0] = x; frame[1] = y; frame[2] = w; frame[3] = h
    measure(
      MeasureSpec.makeMeasureSpec(w.toInt(), MeasureSpec.EXACTLY),
      MeasureSpec.makeMeasureSpec(h.toInt(), MeasureSpec.EXACTLY))
    applyFrame(frame)
  }

  override fun setLook(background: Int, borderColor: Int, border: OrbitSides, radius: Float, opacity: Float) =
    applyLook(background, borderColor, border, radius, opacity)

  // A text field lays its text out in onMeasure: measure it at its frame.
  override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
    super.onMeasure(
      MeasureSpec.makeMeasureSpec(frame[2].toInt(), MeasureSpec.EXACTLY),
      MeasureSpec.makeMeasureSpec(frame[3].toInt(), MeasureSpec.EXACTLY))
  }
}

/** `readonly` as in HTML: only the app, `muted` while it writes, changes the text. */
internal class ReadOnly(private val muted: () -> Boolean) : InputFilter {
  override fun filter(source: CharSequence, start: Int, end: Int, dest: Spanned, dstart: Int, dend: Int): CharSequence? =
    if (muted()) null else dest.subSequence(dstart, dend)
}

/**
 * `maxlength` as HTML keeps it: an edit may not make the value longer than
 * `max`, nor longer than it already is when the app set it longer. Android's
 * LengthFilter caps at `max` alone: over it, it turns any replacement into
 * "", and a keyboard that composes the current word (SwiftKey replaces "B"
 * by "Bx") erased the "B". `refused` runs when part of an edit is left out.
 */
internal class MaxLength(private val max: Int, private val refused: () -> Unit) : InputFilter {
  override fun filter(source: CharSequence, start: Int, end: Int, dest: Spanned, dstart: Int, dend: Int): CharSequence? {
    val room = maxOf(max, dest.length) - (dest.length - (dend - dstart))
    if (room >= end - start) return null
    refused()
    if (room <= 0) return ""
    var keep = start + room
    if (Character.isHighSurrogate(source[keep - 1])) keep--
    return source.subSequence(start, keep)
  }
}
