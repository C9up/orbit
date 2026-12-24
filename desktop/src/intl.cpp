// `__orbitIntl`: what js/intl.ts builds `Intl` on, one thin function over ICU
// each. Hermes has an `Intl` of its own, but its ICU half only stands in for
// numbers and parts, and no half has plurals, lists or locales.
//
// Locales come as language tags with their `-u-` keywords, checked in JS; the
// objects handed out are opaque, and freed with the JS value.

#include "intl.h"
#include "icu.h"

#include <limits>
#include <memory>
#include <string>
#include <unordered_set>
#include <vector>

#ifdef _WIN32
#include <windows.h>
#elif defined(__APPLE__)
#include <dlfcn.h>
#endif

namespace {

namespace jsi = facebook::jsi;

const UChar* chars(const std::u16string& text) { return reinterpret_cast<const UChar*>(text.data()); }
int32_t length(const std::u16string& text) { return static_cast<int32_t>(text.size()); }

/// Throws ICU's failure, which JS turns into the error the standard asks for.
void check(jsi::Runtime& rt, UErrorCode code, const char* what) {
  if (U_FAILURE(code)) {
    throw jsi::JSError(rt, std::string("Intl: ") + what + " failed (" + std::to_string(static_cast<int>(code)) + ")");
  }
}

/// Runs `fill(buffer, capacity, &code)`, again when its text is longer.
template <typename Fill>
std::u16string text(jsi::Runtime& rt, const char* what, Fill fill) {
  std::u16string out(128, u'\0');
  UErrorCode code = U_ZERO_ERROR;
  int32_t size = fill(reinterpret_cast<UChar*>(&out[0]), length(out), &code);
  if (code == U_BUFFER_OVERFLOW_ERROR) {
    out.resize(static_cast<size_t>(size) + 1);
    code = U_ZERO_ERROR;
    size = fill(reinterpret_cast<UChar*>(&out[0]), length(out), &code);
  }
  check(rt, code, what);
  out.resize(static_cast<size_t>(size));
  return out;
}

/// The same for ICU's identifiers; empty when it fails.
template <typename Fill>
std::string identifier(Fill fill) {
  std::string out(192, '\0');
  UErrorCode code = U_ZERO_ERROR;
  int32_t size = fill(&out[0], static_cast<int32_t>(out.size()), &code);
  if (code == U_BUFFER_OVERFLOW_ERROR) {
    out.resize(static_cast<size_t>(size) + 1);
    code = U_ZERO_ERROR;
    size = fill(&out[0], static_cast<int32_t>(out.size()), &code);
  }
  if (U_FAILURE(code)) {
    return {};
  }
  out.resize(static_cast<size_t>(size));
  return out;
}

std::string toIcu(const std::string& tag) {
  return identifier([&](char* out, int32_t size, UErrorCode* code) {
    return uloc_forLanguageTag(tag.c_str(), out, size, nullptr, code);
  });
}

std::string toTag(const std::string& locale) {
  return identifier([&](char* out, int32_t size, UErrorCode* code) {
    return uloc_toLanguageTag(locale.c_str(), out, size, true, code);
  });
}

jsi::Value js(jsi::Runtime& rt, const std::u16string& text) {
  return jsi::Value(jsi::String::createFromUtf16(rt, text));
}
jsi::Value js(jsi::Runtime& rt, const std::string& text) { return jsi::Value(jsi::String::createFromUtf8(rt, text)); }

std::u16string wide(jsi::Runtime& rt, const jsi::Value& value) { return value.asString(rt).utf16(rt); }
std::string narrow(jsi::Runtime& rt, const jsi::Value& value) { return value.asString(rt).utf8(rt); }
std::string locale(jsi::Runtime& rt, const jsi::Value& value) { return toIcu(narrow(rt, value)); }
template <typename T>
T choice(const jsi::Value& value) {
  return static_cast<T>(static_cast<int>(value.asNumber()));
}

template <typename T, void(ORBIT_ICU* Close)(T*)>
struct Closer {
  void operator()(T* it) const { Close(it); }
};
template <typename T, void(ORBIT_ICU* Close)(T*)>
using Owned = std::unique_ptr<T, Closer<T, Close>>;

using Collator = Owned<UCollator, ucol_close>;
using Calendar = Owned<UCalendar, ucal_close>;
using DateFormat = Owned<UDateFormat, udat_close>;
using Patterns = Owned<UDateTimePatternGenerator, udatpg_close>;
using Fields = Owned<UFieldPositionIterator, ufieldpositer_close>;
using Field = Owned<UConstrainedFieldPosition, ucfpos_close>;
using DateRange = Owned<UDateIntervalFormat, udtitvfmt_close>;
using DateRangeText = Owned<UFormattedDateInterval, udtitvfmt_closeResult>;
using NumberFormat = Owned<UNumberFormatter, unumf_close>;
using NumberText = Owned<UFormattedNumber, unumf_closeResult>;
using Plurals = Owned<UPluralRules, uplrules_close>;
using List = Owned<UListFormatter, ulistfmt_close>;
using ListText = Owned<UFormattedList, ulistfmt_closeResult>;
using Relative = Owned<URelativeDateTimeFormatter, ureldatefmt_close>;
using RelativeText = Owned<UFormattedRelativeDateTime, ureldatefmt_closeResult>;
using Names = Owned<ULocaleDisplayNames, uldn_close>;
using Breaks = Owned<UBreakIterator, ubrk_close>;
using System = Owned<UNumberingSystem, unumsys_close>;
using Enumeration = Owned<UEnumeration, uenum_close>;

const NewerIcu& newer() {
  static const NewerIcu found = [] {
    NewerIcu icu;
#if defined(ORBIT_ICU_HEADERS)
    icu.openListForType = ulistfmt_openForType;
    icu.openRange = unumrf_openForSkeletonWithCollapseAndIdentityFallback;
    icu.closeRange = unumrf_close;
    icu.openRangeResult = unumrf_openResult;
    icu.closeRangeResult = unumrf_closeResult;
    icu.formatRange = unumrf_formatDecimalRange;
    icu.rangeAsValue = unumrf_resultAsValue;
#else
#if defined(_WIN32)
    HMODULE library = GetModuleHandleW(L"icu.dll");
    auto find = [&](auto& slot, const char* name) {
      slot = reinterpret_cast<std::remove_reference_t<decltype(slot)>>(
          reinterpret_cast<void*>(library ? GetProcAddress(library, name) : nullptr));
    };
#else
    auto find = [&](auto& slot, const char* name) {
      slot = reinterpret_cast<std::remove_reference_t<decltype(slot)>>(dlsym(RTLD_DEFAULT, name));
    };
#endif
    find(icu.openListForType, "ulistfmt_openForType");
    find(icu.openRange, "unumrf_openForSkeletonWithCollapseAndIdentityFallback");
    find(icu.closeRange, "unumrf_close");
    find(icu.openRangeResult, "unumrf_openResult");
    find(icu.closeRangeResult, "unumrf_closeResult");
    find(icu.formatRange, "unumrf_formatDecimalRange");
    find(icu.rangeAsValue, "unumrf_resultAsValue");
    if (!icu.closeRange || !icu.openRangeResult || !icu.closeRangeResult || !icu.formatRange || !icu.rangeAsValue) {
      icu.openRange = nullptr;
    }
#endif
    return icu;
  }();
  return found;
}

struct NumberRange {
  UNumberRangeFormatter* it;
  explicit NumberRange(UNumberRangeFormatter* it) : it(it) {}
  NumberRange(NumberRange&& other) : it(other.it) { other.it = nullptr; }
  ~NumberRange() {
    if (it) {
      newer().closeRange(it);
    }
  }
};

template <typename T>
struct Handle : jsi::NativeState {
  explicit Handle(T it) : it(std::move(it)) {}
  T it;
};

template <typename T>
jsi::Value hand(jsi::Runtime& rt, T it) {
  jsi::Object out(rt);
  out.setNativeState(rt, std::make_shared<Handle<T>>(std::move(it)));
  return jsi::Value(std::move(out));
}

template <typename T>
T& held(jsi::Runtime& rt, const jsi::Value& value) {
  auto state = std::dynamic_pointer_cast<Handle<T>>(value.asObject(rt).getNativeState(rt));
  if (!state) {
    throw jsi::JSError(rt, "Intl: not that kind of object");
  }
  return state->it;
}

jsi::Value strings(jsi::Runtime& rt, Enumeration names) {
  std::vector<std::string> all;
  UErrorCode code = U_ZERO_ERROR;
  while (names) {
    const char* name = uenum_next(names.get(), nullptr, &code);
    if (name == nullptr || U_FAILURE(code)) {
      break;
    }
    all.emplace_back(name);
  }
  jsi::Array out(rt, all.size());
  for (size_t i = 0; i < all.size(); i++) {
    out.setValueAtIndex(rt, i, js(rt, all[i]));
  }
  return jsi::Value(std::move(out));
}

/// `[text, category, field, begin, end, …]`
struct Parts {
  std::vector<int32_t> fields;
  jsi::Value with(jsi::Runtime& rt, const std::u16string& text) const {
    jsi::Array out(rt, fields.size() + 1);
    out.setValueAtIndex(rt, 0, js(rt, text));
    for (size_t i = 0; i < fields.size(); i++) {
      out.setValueAtIndex(rt, i + 1, static_cast<double>(fields[i]));
    }
    return jsi::Value(std::move(out));
  }
};

/// A result's text, or with `parts` its fields too.
jsi::Value formatted(jsi::Runtime& rt, const UFormattedValue* value, bool parts) {
  UErrorCode code = U_ZERO_ERROR;
  int32_t size = 0;
  const UChar* start = ufmtval_getString(value, &size, &code);
  check(rt, code, "reading a text");
  std::u16string text(reinterpret_cast<const char16_t*>(start), static_cast<size_t>(size));
  if (!parts) {
    return js(rt, text);
  }
  Parts out;
  Field field(ucfpos_open(&code));
  while (!U_FAILURE(code) && ufmtval_nextPosition(value, field.get(), &code)) {
    int32_t begin = 0;
    int32_t end = 0;
    ucfpos_getIndexes(field.get(), &begin, &end, &code);
    int32_t category = ucfpos_getCategory(field.get(), &code);
    int32_t kind = ucfpos_getField(field.get(), &code);
    out.fields.insert(out.fields.end(), {category, kind, begin, end});
  }
  check(rt, code, "reading the parts");
  return out.with(rt, text);
}

/// Every locale ICU has, as tags; one with a script also without, as
/// `zh-TW` for `zh-Hant-TW`.
const std::unordered_set<std::string>& available() {
  static const auto* tags = [] {
    auto* out = new std::unordered_set<std::string>();
    for (int32_t i = 0, count = uloc_countAvailable(); i < count; i++) {
      std::string tag = toTag(uloc_getAvailable(i));
      size_t script = tag.find('-');
      if (script != std::string::npos && tag.size() > script + 5 && tag[script + 5] == '-') {
        out->insert(tag.substr(0, script) + tag.substr(script + 5));
      }
      out->insert(std::move(tag));
    }
    return out;
  }();
  return *tags;
}

Patterns patternsOf(jsi::Runtime& rt, const std::string& locale) {
  UErrorCode code = U_ZERO_ERROR;
  Patterns out(udatpg_open(locale.c_str(), &code));
  check(rt, code, "opening the date patterns");
  return out;
}

constexpr auto kPattern = static_cast<UDateFormatStyle>(-2);

DateFormat openDate(
    jsi::Runtime& rt, const std::string& locale, UDateFormatStyle date, UDateFormatStyle time,
    const std::u16string& zone, const std::u16string& pattern) {
  UErrorCode code = U_ZERO_ERROR;
  DateFormat out(udat_open(
      time, date, locale.c_str(), zone.empty() ? nullptr : chars(zone), length(zone),
      date == kPattern ? chars(pattern) : nullptr, length(pattern), &code));
  check(rt, code, "opening a date format");
  return out;
}

NumberText numberOf(jsi::Runtime& rt, const NumberFormat& format, const jsi::Value& value) {
  UErrorCode code = U_ZERO_ERROR;
  NumberText out(unumf_openResult(&code));
  if (value.isNumber()) {
    double number = value.getNumber();
    // One of JS's has a sign, which ICU would write.
    unumf_formatDouble(
        format.get(), number == number ? number : std::numeric_limits<double>::quiet_NaN(), out.get(), &code);
  } else {
    std::string digits = narrow(rt, value);
    unumf_formatDecimal(format.get(), digits.data(), static_cast<int32_t>(digits.size()), out.get(), &code);
  }
  check(rt, code, "formatting a number");
  return out;
}

using Args = const jsi::Value*;
struct Entry {
  const char* name;
  unsigned arity;
  jsi::Value (*run)(jsi::Runtime&, Args);
};

const Entry kLocales[] = {
    {"defaultLocale", 0, [](jsi::Runtime& rt, Args) { return js(rt, toTag(uloc_getDefault())); }},
    {"canonical", 1,
     [](jsi::Runtime& rt, Args a) {
       std::string icu = locale(rt, a[0]);
       return js(rt, icu.empty() ? icu : toTag(icu));
     }},
    {"has", 1, [](jsi::Runtime& rt, Args a) { return jsi::Value(available().count(narrow(rt, a[0])) > 0); }},
    {"maximize", 1,
     [](jsi::Runtime& rt, Args a) {
       std::string from = locale(rt, a[0]);
       return js(rt, toTag(identifier([&](char* out, int32_t size, UErrorCode* code) {
                   return uloc_addLikelySubtags(from.c_str(), out, size, code);
                 })));
     }},
    {"minimize", 1,
     [](jsi::Runtime& rt, Args a) {
       std::string from = locale(rt, a[0]);
       return js(rt, toTag(identifier([&](char* out, int32_t size, UErrorCode* code) {
                   return uloc_minimizeSubtags(from.c_str(), out, size, code);
                 })));
     }},
    {"isRtl", 1,
     [](jsi::Runtime& rt, Args a) {
       UErrorCode code = U_ZERO_ERROR;
       return jsi::Value(static_cast<int>(uloc_getCharacterOrientation(locale(rt, a[0]).c_str(), &code)) == 1);
     }},
    // The first day of the week, the days its first week needs, then what
    // each day from Sunday is: 0 is worked, anything else the weekend.
    {"week", 1,
     [](jsi::Runtime& rt, Args a) {
       UErrorCode code = U_ZERO_ERROR;
       Calendar calendar(
           ucal_open(nullptr, 0, locale(rt, a[0]).c_str(), static_cast<UCalendarType>(0), &code));
       check(rt, code, "opening a calendar");
       jsi::Array out(rt, 9);
       for (int i = 1; i <= 2; i++) {
         out.setValueAtIndex(rt, i - 1, ucal_getAttribute(calendar.get(), static_cast<UCalendarAttribute>(i)));
       }
       for (int day = 1; day <= 7; day++) {
         auto type = ucal_getDayOfWeekType(calendar.get(), static_cast<UCalendarDaysOfWeek>(day), &code);
         out.setValueAtIndex(rt, day + 1, static_cast<int>(type));
       }
       return jsi::Value(std::move(out));
     }},
    {"calendars", 2,
     [](jsi::Runtime& rt, Args a) {
       UErrorCode code = U_ZERO_ERROR;
       return strings(
           rt, Enumeration(ucal_getKeywordValuesForLocale("ca", locale(rt, a[0]).c_str(), a[1].getBool(), &code)));
     }},
    // A locale's, or when it is empty every one there is.
    {"collations", 2,
     [](jsi::Runtime& rt, Args a) {
       UErrorCode code = U_ZERO_ERROR;
       if (narrow(rt, a[0]).empty()) {
         return strings(rt, Enumeration(ucol_getKeywordValues("collation", &code)));
       }
       return strings(
           rt, Enumeration(ucol_getKeywordValuesForLocale("co", locale(rt, a[0]).c_str(), a[1].getBool(), &code)));
     }},
    {"numberingSystem", 1,
     [](jsi::Runtime& rt, Args a) {
       UErrorCode code = U_ZERO_ERROR;
       System system(unumsys_open(locale(rt, a[0]).c_str(), &code));
       return js(rt, std::string(U_FAILURE(code) ? "latn" : unumsys_getName(system.get())));
     }},
    // Those whose digits stand for themselves, the only ones a format takes.
    {"numberingSystems", 0,
     [](jsi::Runtime& rt, Args) {
       UErrorCode code = U_ZERO_ERROR;
       Enumeration names(unumsys_openAvailableNames(&code));
       std::vector<std::string> all;
       while (names) {
         const char* name = uenum_next(names.get(), nullptr, &code);
         if (name == nullptr || U_FAILURE(code)) {
           break;
         }
         UErrorCode opened = U_ZERO_ERROR;
         System system(unumsys_openByName(name, &opened));
         if (!U_FAILURE(opened) && !unumsys_isAlgorithmic(system.get())) {
           all.emplace_back(name);
         }
       }
       jsi::Array out(rt, all.size());
       for (size_t i = 0; i < all.size(); i++) {
         out.setValueAtIndex(rt, i, js(rt, all[i]));
       }
       return jsi::Value(std::move(out));
     }},
    {"timeZones", 0,
     [](jsi::Runtime& rt, Args) {
       UErrorCode code = U_ZERO_ERROR;
       return strings(rt, Enumeration(ucal_openTimeZones(&code)));
     }},
    // One name for each zone, of a region or, when empty, of the world.
    {"zonesOf", 1,
     [](jsi::Runtime& rt, Args a) {
       UErrorCode code = U_ZERO_ERROR;
       std::string region = narrow(rt, a[0]);
       return strings(
           rt, Enumeration(ucal_openTimeZoneIDEnumeration(
                   static_cast<USystemTimeZoneType>(1), region.empty() ? nullptr : region.c_str(), nullptr, &code)));
     }},
    {"defaultTimeZone", 0,
     [](jsi::Runtime& rt, Args) {
       return js(rt, text(rt, "reading the time zone", [](UChar* out, int32_t size, UErrorCode* code) {
                   return ucal_getDefaultTimeZone(out, size, code);
                 }));
     }},
    {"currencies", 0,
     [](jsi::Runtime& rt, Args) {
       UErrorCode code = U_ZERO_ERROR;
       // Common ones, still in use.
       return strings(rt, Enumeration(ucurr_openISOCurrencies(1 | 8, &code)));
     }},
    {"currencyDigits", 1,
     [](jsi::Runtime& rt, Args a) {
       UErrorCode code = U_ZERO_ERROR;
       return jsi::Value(ucurr_getDefaultFractionDigits(chars(wide(rt, a[0])), &code));
     }},
    {"lower", 2,
     [](jsi::Runtime& rt, Args a) {
       std::string where = locale(rt, a[0]);
       std::u16string from = wide(rt, a[1]);
       return js(rt, text(rt, "lowering", [&](UChar* out, int32_t size, UErrorCode* code) {
                   return u_strToLower(out, size, chars(from), length(from), where.c_str(), code);
                 }));
     }},
    {"upper", 2,
     [](jsi::Runtime& rt, Args a) {
       std::string where = locale(rt, a[0]);
       std::u16string from = wide(rt, a[1]);
       return js(rt, text(rt, "raising", [&](UChar* out, int32_t size, UErrorCode* code) {
                   return u_strToUpper(out, size, chars(from), length(from), where.c_str(), code);
                 }));
     }},
};

const Entry kFormats[] = {
    // Attributes come as pairs of ICU's numbers.
    {"collator", 2,
     [](jsi::Runtime& rt, Args a) {
       UErrorCode code = U_ZERO_ERROR;
       Collator out(ucol_open(locale(rt, a[0]).c_str(), &code));
       check(rt, code, "opening a collator");
       jsi::Array pairs = a[1].asObject(rt).asArray(rt);
       for (size_t i = 0; i + 1 < pairs.size(rt); i += 2) {
         ucol_setAttribute(
             out.get(), choice<UColAttribute>(pairs.getValueAtIndex(rt, i)),
             choice<UColAttributeValue>(pairs.getValueAtIndex(rt, i + 1)), &code);
       }
       check(rt, code, "setting a collator");
       return hand(rt, std::move(out));
     }},
    {"collatorAttribute", 2,
     [](jsi::Runtime& rt, Args a) {
       UErrorCode code = U_ZERO_ERROR;
       return jsi::Value(static_cast<int>(
           ucol_getAttribute(held<Collator>(rt, a[0]).get(), choice<UColAttribute>(a[1]), &code)));
     }},
    {"compare", 3,
     [](jsi::Runtime& rt, Args a) {
       std::u16string x = wide(rt, a[1]);
       std::u16string y = wide(rt, a[2]);
       return jsi::Value(static_cast<int>(
           ucol_strcoll(held<Collator>(rt, a[0]).get(), chars(x), length(x), chars(y), length(y))));
     }},
    {"bestPattern", 2,
     [](jsi::Runtime& rt, Args a) {
       Patterns patterns = patternsOf(rt, locale(rt, a[0]));
       std::u16string skeleton = wide(rt, a[1]);
       return js(rt, text(rt, "finding a pattern", [&](UChar* out, int32_t size, UErrorCode* code) {
                   // The hour as long as asked; the other lengths are the locale's.
                   return udatpg_getBestPatternWithOptions(
                       patterns.get(), chars(skeleton), length(skeleton),
                       static_cast<UDateTimePatternMatchOptions>(1 << 11), out, size, code);
                 }));
     }},
    {"skeleton", 2,
     [](jsi::Runtime& rt, Args a) {
       Patterns patterns = patternsOf(rt, locale(rt, a[0]));
       std::u16string pattern = wide(rt, a[1]);
       return js(rt, text(rt, "reading a pattern", [&](UChar* out, int32_t size, UErrorCode* code) {
                   return udatpg_getSkeleton(patterns.get(), chars(pattern), length(pattern), out, size, code);
                 }));
     }},
    {"stylePattern", 3,
     [](jsi::Runtime& rt, Args a) {
       DateFormat format = openDate(
           rt, locale(rt, a[0]), choice<UDateFormatStyle>(a[1]), choice<UDateFormatStyle>(a[2]), u"UTC", {});
       return js(rt, text(rt, "reading a pattern", [&](UChar* out, int32_t size, UErrorCode* code) {
                   return udat_toPattern(format.get(), false, out, size, code);
                 }));
     }},
    {"dateFormat", 3,
     [](jsi::Runtime& rt, Args a) {
       DateFormat out = openDate(rt, locale(rt, a[0]), kPattern, kPattern, wide(rt, a[1]), wide(rt, a[2]));
       // As the standard has it, today's calendar reaches back for ever. A
       // calendar other than the Gregorian one takes no notice.
       UErrorCode code = U_ZERO_ERROR;
       Calendar calendar(ucal_clone(udat_getCalendar(out.get()), &code));
       UErrorCode other = U_ZERO_ERROR;
       ucal_setGregorianChange(calendar.get(), -8.64e15, &other);
       if (!U_FAILURE(code) && !U_FAILURE(other)) {
         udat_setCalendar(out.get(), calendar.get());
       }
       return hand(rt, std::move(out));
     }},
    {"calendarOf", 1,
     [](jsi::Runtime& rt, Args a) {
       UErrorCode code = U_ZERO_ERROR;
       const char* type = ucal_getType(udat_getCalendar(held<DateFormat>(rt, a[0]).get()), &code);
       return js(rt, std::string(type == nullptr ? "gregorian" : type));
     }},
    {"formatDate", 3,
     [](jsi::Runtime& rt, Args a) {
       DateFormat& format = held<DateFormat>(rt, a[0]);
       double at = a[1].asNumber();
       bool parts = a[2].getBool();
       UErrorCode code = U_ZERO_ERROR;
       Fields fields(parts ? ufieldpositer_open(&code) : nullptr);
       std::u16string out = text(rt, "formatting a date", [&](UChar* out, int32_t size, UErrorCode* code) {
         return udat_formatForFields(format.get(), at, out, size, fields.get(), code);
       });
       if (!parts) {
         return js(rt, out);
       }
       Parts found;
       int32_t begin = 0;
       int32_t end = 0;
       for (int32_t field; (field = ufieldpositer_next(fields.get(), &begin, &end)) >= 0;) {
         found.fields.insert(found.fields.end(), {1, field, begin, end});
       }
       return found.with(rt, out);
     }},
    {"dateRange", 3,
     [](jsi::Runtime& rt, Args a) {
       std::u16string zone = wide(rt, a[1]);
       std::u16string skeleton = wide(rt, a[2]);
       UErrorCode code = U_ZERO_ERROR;
       DateRange out(udtitvfmt_open(
           locale(rt, a[0]).c_str(), chars(skeleton), length(skeleton), chars(zone), length(zone), &code));
       check(rt, code, "opening a date range");
       return hand(rt, std::move(out));
     }},
    {"formatDateRange", 4,
     [](jsi::Runtime& rt, Args a) {
       UErrorCode code = U_ZERO_ERROR;
       DateRangeText out(udtitvfmt_openResult(&code));
       udtitvfmt_formatToResult(
           held<DateRange>(rt, a[0]).get(), a[1].asNumber(), a[2].asNumber(), out.get(), &code);
       check(rt, code, "formatting a date range");
       return formatted(rt, udtitvfmt_resultAsValue(out.get(), &code), a[3].getBool());
     }},
    {"numberFormat", 2,
     [](jsi::Runtime& rt, Args a) {
       std::u16string skeleton = wide(rt, a[1]);
       UErrorCode code = U_ZERO_ERROR;
       NumberFormat out(
           unumf_openForSkeletonAndLocale(chars(skeleton), length(skeleton), locale(rt, a[0]).c_str(), &code));
       check(rt, code, "opening a number format");
       return hand(rt, std::move(out));
     }},
    // A number, or its decimal digits.
    {"formatNumber", 3,
     [](jsi::Runtime& rt, Args a) {
       NumberText out = numberOf(rt, held<NumberFormat>(rt, a[0]), a[1]);
       UErrorCode code = U_ZERO_ERROR;
       return formatted(rt, unumf_resultAsValue(out.get(), &code), a[2].getBool());
     }},
    // Null where ICU is too old to have them.
    {"numberRange", 2,
     [](jsi::Runtime& rt, Args a) {
       if (!newer().openRange) {
         return jsi::Value::null();
       }
       std::u16string skeleton = wide(rt, a[1]);
       UErrorCode code = U_ZERO_ERROR;
       NumberRange out(newer().openRange(
           chars(skeleton), length(skeleton), static_cast<UNumberRangeCollapse>(0),
           static_cast<UNumberRangeIdentityFallback>(2), locale(rt, a[0]).c_str(), nullptr, &code));
       check(rt, code, "opening a number range");
       return hand(rt, std::move(out));
     }},
    {"formatNumberRange", 4,
     [](jsi::Runtime& rt, Args a) {
       const NewerIcu& icu = newer();
       NumberRange& range = held<NumberRange>(rt, a[0]);
       std::string from = narrow(rt, a[1]);
       std::string to = narrow(rt, a[2]);
       UErrorCode code = U_ZERO_ERROR;
       std::unique_ptr<UFormattedNumberRange, void(ORBIT_ICU*)(UFormattedNumberRange*)> out(
           icu.openRangeResult(&code), icu.closeRangeResult);
       icu.formatRange(
           range.it, from.data(), static_cast<int32_t>(from.size()), to.data(), static_cast<int32_t>(to.size()),
           out.get(), &code);
       check(rt, code, "formatting a number range");
       return formatted(rt, icu.rangeAsValue(out.get(), &code), a[3].getBool());
     }},
    {"plurals", 2,
     [](jsi::Runtime& rt, Args a) {
       UErrorCode code = U_ZERO_ERROR;
       Plurals out(uplrules_openForType(locale(rt, a[0]).c_str(), choice<UPluralType>(a[1]), &code));
       check(rt, code, "opening the plural rules");
       return hand(rt, std::move(out));
     }},
    // Of a number as its format writes it: `1.0` is not `1`.
    {"plural", 3,
     [](jsi::Runtime& rt, Args a) {
       Plurals& plurals = held<Plurals>(rt, a[0]);
       NumberText number = numberOf(rt, held<NumberFormat>(rt, a[1]), a[2]);
       return js(rt, text(rt, "choosing a plural", [&](UChar* out, int32_t size, UErrorCode* code) {
                   return uplrules_selectFormatted(plurals.get(), number.get(), out, size, code);
                 }));
     }},
    {"pluralKeywords", 1,
     [](jsi::Runtime& rt, Args a) {
       UErrorCode code = U_ZERO_ERROR;
       return strings(rt, Enumeration(uplrules_getKeywords(held<Plurals>(rt, a[0]).get(), &code)));
     }},
    // Null for what the ICU of Windows 10 lacks: any list but a long "and".
    {"list", 3,
     [](jsi::Runtime& rt, Args a) {
       if (!newer().openListForType && (a[1].asNumber() != 0 || a[2].asNumber() != 0)) {
         return jsi::Value::null();
       }
       std::string where = locale(rt, a[0]);
       UErrorCode code = U_ZERO_ERROR;
       List out(
           newer().openListForType
               ? newer().openListForType(
                     where.c_str(), choice<UListFormatterType>(a[1]), choice<UListFormatterWidth>(a[2]), &code)
               : ulistfmt_open(where.c_str(), &code));
       check(rt, code, "opening a list format");
       return hand(rt, std::move(out));
     }},
    {"formatList", 3,
     [](jsi::Runtime& rt, Args a) {
       jsi::Array items = a[1].asObject(rt).asArray(rt);
       std::vector<std::u16string> all;
       for (size_t i = 0; i < items.size(rt); i++) {
         all.push_back(wide(rt, items.getValueAtIndex(rt, i)));
       }
       std::vector<const UChar*> starts;
       std::vector<int32_t> lengths;
       for (const std::u16string& item : all) {
         starts.push_back(chars(item));
         lengths.push_back(length(item));
       }
       UErrorCode code = U_ZERO_ERROR;
       ListText out(ulistfmt_openResult(&code));
       ulistfmt_formatStringsToResult(
           held<List>(rt, a[0]).get(), starts.data(), lengths.data(), static_cast<int32_t>(all.size()), out.get(),
           &code);
       check(rt, code, "formatting a list");
       return formatted(rt, ulistfmt_resultAsValue(out.get(), &code), a[2].getBool());
     }},
    {"relative", 2,
     [](jsi::Runtime& rt, Args a) {
       std::string where = locale(rt, a[0]);
       UErrorCode code = U_ZERO_ERROR;
       // Its numbers are a decimal format's, which it takes over.
       UNumberFormat* numbers =
           unum_open(static_cast<UNumberFormatStyle>(1), nullptr, 0, where.c_str(), nullptr, &code);
       Relative out(ureldatefmt_open(
           where.c_str(), numbers, choice<UDateRelativeDateTimeFormatterStyle>(a[1]),
           static_cast<UDisplayContext>(1 << 8), &code));
       check(rt, code, "opening a relative time format");
       return hand(rt, std::move(out));
     }},
    // Value, unit, whether always a number, whether in parts.
    {"formatRelative", 5,
     [](jsi::Runtime& rt, Args a) {
       Relative& format = held<Relative>(rt, a[0]);
       UErrorCode code = U_ZERO_ERROR;
       RelativeText out(ureldatefmt_openResult(&code));
       auto run = a[3].getBool() ? ureldatefmt_formatNumericToResult : ureldatefmt_formatToResult;
       run(format.get(), a[1].asNumber(), choice<URelativeDateTimeUnit>(a[2]), out.get(), &code);
       check(rt, code, "formatting a relative time");
       return formatted(rt, ureldatefmt_resultAsValue(out.get(), &code), a[4].getBool());
     }},
    {"names", 3,
     [](jsi::Runtime& rt, Args a) {
       UDisplayContext contexts[] = {
           static_cast<UDisplayContext>(a[2].getBool() ? 1 : 0),
           static_cast<UDisplayContext>((1 << 8) + 0),
           static_cast<UDisplayContext>((2 << 8) + (a[1].getBool() ? 1 : 0)),
           static_cast<UDisplayContext>((3 << 8) + 1),
       };
       UErrorCode code = U_ZERO_ERROR;
       Names out(uldn_openForContext(locale(rt, a[0]).c_str(), contexts, 4, &code));
       check(rt, code, "opening the display names");
       return hand(rt, std::move(out));
     }},
    // Of a language, script, region or calendar; empty when it has none.
    {"nameOf", 3,
     [](jsi::Runtime& rt, Args a) {
       Names& names = held<Names>(rt, a[0]);
       std::string what = narrow(rt, a[1]);
       std::string of = narrow(rt, a[2]);
       std::string icu = toIcu(of);
       std::u16string out(256, u'\0');
       UErrorCode code = U_ZERO_ERROR;
       UChar* to = reinterpret_cast<UChar*>(&out[0]);
       int32_t size = what == "language" ? uldn_localeDisplayName(names.get(), icu.c_str(), to, 256, &code)
           : what == "script"            ? uldn_scriptDisplayName(names.get(), of.c_str(), to, 256, &code)
           : what == "region"            ? uldn_regionDisplayName(names.get(), of.c_str(), to, 256, &code)
                              : uldn_keyValueDisplayName(names.get(), "calendar", of.c_str(), to, 256, &code);
       out.resize(U_FAILURE(code) || size < 0 || size > 256 ? 0 : static_cast<size_t>(size));
       return js(rt, out);
     }},
    {"fieldName", 3,
     [](jsi::Runtime& rt, Args a) {
       Patterns patterns = patternsOf(rt, locale(rt, a[0]));
       return js(rt, text(rt, "naming a field", [&](UChar* out, int32_t size, UErrorCode* code) {
                   return udatpg_getFieldDisplayName(
                       patterns.get(), choice<UDateTimePatternField>(a[1]), choice<UDateTimePGDisplayWidth>(a[2]),
                       out, size, code);
                 }));
     }},
    {"currencyName", 3,
     [](jsi::Runtime& rt, Args a) {
       std::u16string currency = wide(rt, a[1]);
       UErrorCode code = U_ZERO_ERROR;
       int32_t size = 0;
       const UChar* name = ucurr_getName(
           chars(currency), locale(rt, a[0]).c_str(), choice<UCurrNameStyle>(a[2]), nullptr, &size, &code);
       check(rt, code, "naming a currency");
       return js(rt, std::u16string(reinterpret_cast<const char16_t*>(name), static_cast<size_t>(size)));
     }},
    // Where each segment ends, and the rule that ended it.
    {"segments", 3,
     [](jsi::Runtime& rt, Args a) {
       std::u16string text = wide(rt, a[2]);
       UErrorCode code = U_ZERO_ERROR;
       Breaks breaks(ubrk_open(
           choice<UBreakIteratorType>(a[1]), locale(rt, a[0]).c_str(), chars(text), length(text), &code));
       check(rt, code, "opening a segmenter");
       std::vector<int32_t> ends;
       ubrk_first(breaks.get());
       for (int32_t end; (end = ubrk_next(breaks.get())) >= 0;) {
         ends.push_back(end);
         ends.push_back(ubrk_getRuleStatus(breaks.get()));
       }
       jsi::Array out(rt, ends.size());
       for (size_t i = 0; i < ends.size(); i++) {
         out.setValueAtIndex(rt, i, static_cast<double>(ends[i]));
       }
       return jsi::Value(std::move(out));
     }},
};

} // namespace

void installIntl(jsi::Runtime& rt) {
  jsi::Object out(rt);
  auto add = [&](const Entry& entry) {
    out.setProperty(
        rt, entry.name,
        jsi::Function::createFromHostFunction(
            rt, jsi::PropNameID::forAscii(rt, entry.name), entry.arity,
            [entry](jsi::Runtime& rt, const jsi::Value&, const jsi::Value* args, size_t count) {
              if (count < entry.arity) {
                throw jsi::JSError(rt, std::string("Intl: ") + entry.name + " is missing an argument");
              }
              return entry.run(rt, args);
            }));
  };
  for (const Entry& entry : kLocales) {
    add(entry);
  }
  for (const Entry& entry : kFormats) {
    add(entry);
  }
  rt.global().setProperty(rt, "__orbitIntl", out);
}
