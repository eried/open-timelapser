import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:opentimelapser/licences.dart';

void main() {
  // That none is missing is checked by `tool/licences.py --check`.
  test('the licence page tells of the libraries in the engine', () async {
    TestWidgetsFlutterBinding.ensureInitialized();
    registerLicences();
    final told = <String, String>{};
    await for (final l in LicenseRegistry.licenses) {
      for (final p in l.packages) {
        told[p] = l.paragraphs.map((p) => p.text).join('\n');
      }
    }
    final engine = [for (final p in told.keys) if (RegExp(r'^\S+ \d+\.\d+').hasMatch(p)) p];
    expect(engine.length, greaterThan(100));
    expect(told[engine.firstWhere((p) => p.startsWith('symphonia '))], contains('https://github.com/pdeljanov/Symphonia'));
    expect(told[engine.firstWhere((p) => p.startsWith('wgpu '))], contains('Apache License'));
    expect(told['Barlow Condensed'], contains('SIL OPEN FONT LICENSE'));
    expect(told['ncnn'], contains('Tencent'));
  });
}
