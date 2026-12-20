import 'dart:async';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

/// Real letters instead of the test font's squares, so layouts are checked as people see them.
Future<void> testExecutable(FutureOr<void> Function() main) async {
  TestWidgetsFlutterBinding.ensureInitialized();
  final bytes = File('../engine/core/assets/roboto-medium.ttf').readAsBytesSync();
  await (FontLoader('Roboto')..addFont(Future.value(ByteData.sublistView(bytes)))).load();
  await main();
}
