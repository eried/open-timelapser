/// The licences of what the engine is made with. Flutter knows only those of the app's own packages.
library;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart' show rootBundle;

/// Adds them to Flutter's licence page. The file is written by tool/licences.py.
void registerLicences() => LicenseRegistry.addLicense(() async* {
  final all = await rootBundle.loadString('assets/licences.txt', cache: false);
  for (final one in all.split('\n${'-' * 80}\n')) {
    final end = one.indexOf('\n\n');
    yield LicenseEntryWithLineBreaks(one.substring(0, end).split('\n'), one.substring(end + 2));
  }
});
