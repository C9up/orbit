// The part of ICU's C API that `Intl` stands on.
//
// Linux has ICU's headers, whose macros name a version. Windows (`icu.dll`,
// 10 1903 or later) and macOS (`libicucore`) export plain names and may have
// no header, so what is used is declared here. Linux compiles these
// declarations after ICU's own, which must agree.

#pragma once

#include <cstdint>

#if !defined(_WIN32) && !defined(__APPLE__)
#define ORBIT_ICU_HEADERS
#include <unicode/ubrk.h>
#include <unicode/ucal.h>
#include <unicode/ucol.h>
#include <unicode/ucurr.h>
#include <unicode/udat.h>
#include <unicode/udateintervalformat.h>
#include <unicode/udatpg.h>
#include <unicode/uenum.h>
#include <unicode/ufieldpositer.h>
#include <unicode/uformattedvalue.h>
#include <unicode/uldnames.h>
#include <unicode/ulistformatter.h>
#include <unicode/uloc.h>
#include <unicode/unumberformatter.h>
#include <unicode/unumberrangeformatter.h>
#include <unicode/unumsys.h>
#include <unicode/upluralrules.h>
#include <unicode/ureldatefmt.h>
#include <unicode/ustring.h>
#else
using UChar = char16_t;
using UBool = int8_t;
using UDate = double;
enum UErrorCode : int { U_ZERO_ERROR = 0, U_BUFFER_OVERFLOW_ERROR = 15 };
inline bool U_FAILURE(UErrorCode code) { return code > U_ZERO_ERROR; }
struct UParseError {
  int32_t line;
  int32_t offset;
  UChar preContext[16];
  UChar postContext[16];
};
struct UFieldPosition;
struct UDisplayContextTag;
using UCalendar = void*;
using UDateFormat = void*;
using UNumberFormat = void*;
using UDateTimePatternGenerator = void*;
struct UBreakIterator;
struct UCollator;
struct UConstrainedFieldPosition;
struct UDateIntervalFormat;
struct UEnumeration;
struct UFieldPositionIterator;
struct UFormattedDateInterval;
struct UFormattedList;
struct UFormattedNumber;
struct UFormattedNumberRange;
struct UFormattedRelativeDateTime;
struct UFormattedValue;
struct UListFormatter;
struct ULocaleDisplayNames;
struct UNumberFormatter;
struct UNumberRangeFormatter;
struct UNumberingSystem;
struct UPluralRules;
struct URelativeDateTimeFormatter;
enum UBreakIteratorType : int {};
enum UCalendarAttribute : int {};
enum UCalendarDaysOfWeek : int {};
enum UCalendarType : int {};
enum UCalendarWeekdayType : int {};
enum UColAttribute : int {};
enum UColAttributeValue : int {};
enum UCollationResult : int {};
enum UCurrNameStyle : int {};
enum UDateFormatStyle : int {};
enum UDateTimePatternField : int {};
enum UDateTimePatternMatchOptions : int {};
enum UDateTimePGDisplayWidth : int {};
enum UDateRelativeDateTimeFormatterStyle : int {};
enum UDialectHandling : int {};
enum UDisplayContext : int {};
enum UListFormatterType : int {};
enum UListFormatterWidth : int {};
enum ULayoutType : int {};
enum UNumberRangeCollapse : int {};
enum UNumberRangeIdentityFallback : int {};
enum UNumberFormatStyle : int {};
enum UPluralType : int {};
enum USystemTimeZoneType : int {};
enum URelativeDateTimeUnit : int {};
using ULocaleDisplayNamesPtr = ULocaleDisplayNames;
#endif

#ifdef _WIN32
#define ORBIT_ICU __cdecl
#else
#define ORBIT_ICU
#endif

extern "C" {
const char* ORBIT_ICU uloc_getDefault(void);
int32_t ORBIT_ICU uloc_countAvailable(void);
const char* ORBIT_ICU uloc_getAvailable(int32_t n);
int32_t ORBIT_ICU uloc_forLanguageTag(const char*, char*, int32_t, int32_t*, UErrorCode*);
int32_t ORBIT_ICU uloc_toLanguageTag(const char*, char*, int32_t, UBool, UErrorCode*);
int32_t ORBIT_ICU uloc_addLikelySubtags(const char*, char*, int32_t, UErrorCode*);
int32_t ORBIT_ICU uloc_minimizeSubtags(const char*, char*, int32_t, UErrorCode*);
ULayoutType ORBIT_ICU uloc_getCharacterOrientation(const char*, UErrorCode*);

const char* ORBIT_ICU uenum_next(UEnumeration*, int32_t*, UErrorCode*);
void ORBIT_ICU uenum_close(UEnumeration*);

int32_t ORBIT_ICU u_strToLower(UChar*, int32_t, const UChar*, int32_t, const char*, UErrorCode*);
int32_t ORBIT_ICU u_strToUpper(UChar*, int32_t, const UChar*, int32_t, const char*, UErrorCode*);

UCollator* ORBIT_ICU ucol_open(const char*, UErrorCode*);
void ORBIT_ICU ucol_close(UCollator*);
void ORBIT_ICU ucol_setAttribute(UCollator*, UColAttribute, UColAttributeValue, UErrorCode*);
UColAttributeValue ORBIT_ICU ucol_getAttribute(const UCollator*, UColAttribute, UErrorCode*);
UCollationResult ORBIT_ICU ucol_strcoll(const UCollator*, const UChar*, int32_t, const UChar*, int32_t);
UEnumeration* ORBIT_ICU ucol_getKeywordValues(const char*, UErrorCode*);
UEnumeration* ORBIT_ICU ucol_getKeywordValuesForLocale(const char*, const char*, UBool, UErrorCode*);

UCalendar* ORBIT_ICU ucal_open(const UChar*, int32_t, const char*, UCalendarType, UErrorCode*);
void ORBIT_ICU ucal_close(UCalendar*);
UCalendar* ORBIT_ICU ucal_clone(const UCalendar*, UErrorCode*);
const char* ORBIT_ICU ucal_getType(const UCalendar*, UErrorCode*);
void ORBIT_ICU ucal_setGregorianChange(UCalendar*, UDate, UErrorCode*);
int32_t ORBIT_ICU ucal_getAttribute(const UCalendar*, UCalendarAttribute);
UCalendarWeekdayType ORBIT_ICU ucal_getDayOfWeekType(const UCalendar*, UCalendarDaysOfWeek, UErrorCode*);
int32_t ORBIT_ICU ucal_getDefaultTimeZone(UChar*, int32_t, UErrorCode*);
UEnumeration* ORBIT_ICU ucal_openTimeZones(UErrorCode*);
UEnumeration* ORBIT_ICU ucal_openTimeZoneIDEnumeration(USystemTimeZoneType, const char*, const int32_t*, UErrorCode*);
UEnumeration* ORBIT_ICU ucal_getKeywordValuesForLocale(const char*, const char*, UBool, UErrorCode*);

UDateFormat* ORBIT_ICU udat_open(
    UDateFormatStyle, UDateFormatStyle, const char*, const UChar*, int32_t, const UChar*, int32_t, UErrorCode*);
void ORBIT_ICU udat_close(UDateFormat*);
int32_t ORBIT_ICU udat_toPattern(const UDateFormat*, UBool, UChar*, int32_t, UErrorCode*);
const UCalendar* ORBIT_ICU udat_getCalendar(const UDateFormat*);
void ORBIT_ICU udat_setCalendar(UDateFormat*, const UCalendar*);
int32_t ORBIT_ICU udat_formatForFields(
    const UDateFormat*, UDate, UChar*, int32_t, UFieldPositionIterator*, UErrorCode*);

UFieldPositionIterator* ORBIT_ICU ufieldpositer_open(UErrorCode*);
void ORBIT_ICU ufieldpositer_close(UFieldPositionIterator*);
int32_t ORBIT_ICU ufieldpositer_next(UFieldPositionIterator*, int32_t*, int32_t*);

UDateTimePatternGenerator* ORBIT_ICU udatpg_open(const char*, UErrorCode*);
void ORBIT_ICU udatpg_close(UDateTimePatternGenerator*);
int32_t ORBIT_ICU udatpg_getBestPatternWithOptions(
    UDateTimePatternGenerator*, const UChar*, int32_t, UDateTimePatternMatchOptions, UChar*, int32_t, UErrorCode*);
int32_t ORBIT_ICU udatpg_getFieldDisplayName(
    const UDateTimePatternGenerator*, UDateTimePatternField, UDateTimePGDisplayWidth, UChar*, int32_t, UErrorCode*);
int32_t ORBIT_ICU udatpg_getSkeleton(
    UDateTimePatternGenerator*, const UChar*, int32_t, UChar*, int32_t, UErrorCode*);

UDateIntervalFormat* ORBIT_ICU udtitvfmt_open(
    const char*, const UChar*, int32_t, const UChar*, int32_t, UErrorCode*);
void ORBIT_ICU udtitvfmt_close(UDateIntervalFormat*);
UFormattedDateInterval* ORBIT_ICU udtitvfmt_openResult(UErrorCode*);
void ORBIT_ICU udtitvfmt_closeResult(UFormattedDateInterval*);
const UFormattedValue* ORBIT_ICU udtitvfmt_resultAsValue(const UFormattedDateInterval*, UErrorCode*);
void ORBIT_ICU udtitvfmt_formatToResult(
    const UDateIntervalFormat*, UDate, UDate, UFormattedDateInterval*, UErrorCode*);

UConstrainedFieldPosition* ORBIT_ICU ucfpos_open(UErrorCode*);
void ORBIT_ICU ucfpos_close(UConstrainedFieldPosition*);
int32_t ORBIT_ICU ucfpos_getCategory(const UConstrainedFieldPosition*, UErrorCode*);
int32_t ORBIT_ICU ucfpos_getField(const UConstrainedFieldPosition*, UErrorCode*);
void ORBIT_ICU ucfpos_getIndexes(const UConstrainedFieldPosition*, int32_t*, int32_t*, UErrorCode*);
const UChar* ORBIT_ICU ufmtval_getString(const UFormattedValue*, int32_t*, UErrorCode*);
UBool ORBIT_ICU ufmtval_nextPosition(const UFormattedValue*, UConstrainedFieldPosition*, UErrorCode*);

UNumberFormatter* ORBIT_ICU unumf_openForSkeletonAndLocale(const UChar*, int32_t, const char*, UErrorCode*);
void ORBIT_ICU unumf_close(UNumberFormatter*);
UFormattedNumber* ORBIT_ICU unumf_openResult(UErrorCode*);
void ORBIT_ICU unumf_closeResult(UFormattedNumber*);
void ORBIT_ICU unumf_formatDecimal(
    const UNumberFormatter*, const char*, int32_t, UFormattedNumber*, UErrorCode*);
void ORBIT_ICU unumf_formatDouble(const UNumberFormatter*, double, UFormattedNumber*, UErrorCode*);
const UFormattedValue* ORBIT_ICU unumf_resultAsValue(const UFormattedNumber*, UErrorCode*);

UNumberingSystem* ORBIT_ICU unumsys_open(const char*, UErrorCode*);
void ORBIT_ICU unumsys_close(UNumberingSystem*);
const char* ORBIT_ICU unumsys_getName(const UNumberingSystem*);
UBool ORBIT_ICU unumsys_isAlgorithmic(const UNumberingSystem*);
UEnumeration* ORBIT_ICU unumsys_openAvailableNames(UErrorCode*);
UNumberingSystem* ORBIT_ICU unumsys_openByName(const char*, UErrorCode*);

UNumberFormat* ORBIT_ICU unum_open(
    UNumberFormatStyle, const UChar*, int32_t, const char*, UParseError*, UErrorCode*);

int32_t ORBIT_ICU ucurr_getDefaultFractionDigits(const UChar*, UErrorCode*);
const UChar* ORBIT_ICU ucurr_getName(
    const UChar*, const char*, UCurrNameStyle, UBool*, int32_t*, UErrorCode*);
UEnumeration* ORBIT_ICU ucurr_openISOCurrencies(uint32_t, UErrorCode*);

UPluralRules* ORBIT_ICU uplrules_openForType(const char*, UPluralType, UErrorCode*);
void ORBIT_ICU uplrules_close(UPluralRules*);
int32_t ORBIT_ICU uplrules_selectFormatted(
    const UPluralRules*, const UFormattedNumber*, UChar*, int32_t, UErrorCode*);
UEnumeration* ORBIT_ICU uplrules_getKeywords(const UPluralRules*, UErrorCode*);

UListFormatter* ORBIT_ICU ulistfmt_open(const char*, UErrorCode*);
void ORBIT_ICU ulistfmt_close(UListFormatter*);
UFormattedList* ORBIT_ICU ulistfmt_openResult(UErrorCode*);
void ORBIT_ICU ulistfmt_closeResult(UFormattedList*);
const UFormattedValue* ORBIT_ICU ulistfmt_resultAsValue(const UFormattedList*, UErrorCode*);
void ORBIT_ICU ulistfmt_formatStringsToResult(
    const UListFormatter*, const UChar* const[], const int32_t*, int32_t, UFormattedList*, UErrorCode*);

URelativeDateTimeFormatter* ORBIT_ICU ureldatefmt_open(
    const char*, UNumberFormat*, UDateRelativeDateTimeFormatterStyle, UDisplayContext, UErrorCode*);
void ORBIT_ICU ureldatefmt_close(URelativeDateTimeFormatter*);
UFormattedRelativeDateTime* ORBIT_ICU ureldatefmt_openResult(UErrorCode*);
void ORBIT_ICU ureldatefmt_closeResult(UFormattedRelativeDateTime*);
const UFormattedValue* ORBIT_ICU ureldatefmt_resultAsValue(const UFormattedRelativeDateTime*, UErrorCode*);
void ORBIT_ICU ureldatefmt_formatToResult(
    const URelativeDateTimeFormatter*, double, URelativeDateTimeUnit, UFormattedRelativeDateTime*, UErrorCode*);
void ORBIT_ICU ureldatefmt_formatNumericToResult(
    const URelativeDateTimeFormatter*, double, URelativeDateTimeUnit, UFormattedRelativeDateTime*, UErrorCode*);

ULocaleDisplayNames* ORBIT_ICU uldn_openForContext(const char*, UDisplayContext*, int32_t, UErrorCode*);
void ORBIT_ICU uldn_close(ULocaleDisplayNames*);
int32_t ORBIT_ICU uldn_localeDisplayName(
    const ULocaleDisplayNames*, const char*, UChar*, int32_t, UErrorCode*);
int32_t ORBIT_ICU uldn_scriptDisplayName(
    const ULocaleDisplayNames*, const char*, UChar*, int32_t, UErrorCode*);
int32_t ORBIT_ICU uldn_regionDisplayName(
    const ULocaleDisplayNames*, const char*, UChar*, int32_t, UErrorCode*);
int32_t ORBIT_ICU uldn_keyValueDisplayName(
    const ULocaleDisplayNames*, const char*, const char*, UChar*, int32_t, UErrorCode*);

UBreakIterator* ORBIT_ICU ubrk_open(UBreakIteratorType, const char*, const UChar*, int32_t, UErrorCode*);
void ORBIT_ICU ubrk_close(UBreakIterator*);
int32_t ORBIT_ICU ubrk_first(UBreakIterator*);
int32_t ORBIT_ICU ubrk_next(UBreakIterator*);
int32_t ORBIT_ICU ubrk_getRuleStatus(UBreakIterator*);
}

// Newer than Windows 10 1903's ICU: looked for when the app runs.
using OpenListForType =
    UListFormatter*(ORBIT_ICU*)(const char*, UListFormatterType, UListFormatterWidth, UErrorCode*);
using OpenNumberRange = UNumberRangeFormatter*(ORBIT_ICU*)(const UChar*, int32_t, UNumberRangeCollapse,
                                                           UNumberRangeIdentityFallback, const char*,
                                                           UParseError*, UErrorCode*);
using FormatNumberRange = void(ORBIT_ICU*)(const UNumberRangeFormatter*, const char*, int32_t, const char*,
                                           int32_t, UFormattedNumberRange*, UErrorCode*);
struct NewerIcu {
  OpenListForType openListForType = nullptr;
  OpenNumberRange openRange = nullptr;
  void(ORBIT_ICU* closeRange)(UNumberRangeFormatter*) = nullptr;
  UFormattedNumberRange*(ORBIT_ICU* openRangeResult)(UErrorCode*) = nullptr;
  void(ORBIT_ICU* closeRangeResult)(UFormattedNumberRange*) = nullptr;
  FormatNumberRange formatRange = nullptr;
  const UFormattedValue*(ORBIT_ICU* rangeAsValue)(const UFormattedNumberRange*, UErrorCode*) = nullptr;
};
