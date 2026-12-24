#pragma once

#include <jsi/jsi.h>

/// Sets `__orbitIntl`, for js/intl.ts.
void installIntl(facebook::jsi::Runtime& rt);
