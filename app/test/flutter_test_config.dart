import 'dart:async';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:opentimelapser/device.dart';

/// Real letters instead of the test font's squares, so layouts are checked as people see them.
Future<void> testExecutable(FutureOr<void> Function() main) async {
  TestWidgetsFlutterBinding.ensureInitialized();
  final bytes = File('test/roboto-medium.ttf').readAsBytesSync();
  // The drives of the computer they run on are none of their business.
  placesForCards = () async => const [];
  await (FontLoader('Roboto')..addFont(Future.value(ByteData.sublistView(bytes)))).load();
  await main();
}
