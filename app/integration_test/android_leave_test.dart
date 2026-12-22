/// Starts an export of the newest project on a phone and says how far it is, while somebody
/// leaves the app. Run after android_test.dart, which makes the project.
library;

import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart' show debugPrint;
import 'package:opentimelapser/device.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/main.dart';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized().framePolicy = LiveTestWidgetsFlutterBindingFramePolicy.fullyLive;

  testWidgets('AI fills a gap, and an export goes on without the app in sight', (t) async {
    await t.runAsync(findPlaces);
    final engine = startEngine();
    final events = <Json>[];
    engine.events.listen(events.add);
    await t.pumpWidget(App(engine));
    // Frames stop coming out of sight, so only time passes here.
    Future<void> wait(int ms) => t.runAsync(() => Future<void>.delayed(Duration(milliseconds: ms)));
    engine.call('open', {'project': (engine.call('projects') as List).first['id']});
    while (!events.any((e) => e['event'] == 'ready')) {
      await wait(100);
    }
    // Two photos left out: AI makes them, and the export shows them.
    engine.call('edit', {
      'patch': {
        'decisions': {'20': false, '21': false},
        'gaps': {'20': 'ai'},
      },
    });
    final begun = DateTime.now();
    while (!events.any((e) => e['event'] == 'ai' && (e['state'] == 'idle' || e['state'] == 'failed'))) {
      await wait(200);
    }
    final ai = events.lastWhere((e) => e['event'] == 'ai');
    debugPrint('OTL AI pictures: ${ai['state']} ${ai['detail'] ?? ''} after ${DateTime.now().difference(begun).inMilliseconds} ms');
    expect(ai['state'], 'idle');
    engine.call('edit', {
      'patch': {
        'pace': {'length': 25.0},
        'fx': {'star_trails': 0, 'clock': false},
      },
    });
    await wait(500);
    engine.call('export', {
      'presets': [
        {'preset': 'vertical', 'w': 1920, 'h': 1080, 'name': 'left'},
      ],
      'folder': phoneMovies,
    });
    for (var k = 0; k < 200; k++) {
      await wait(1000);
      final e = events.lastWhere((e) => e['event'] == 'export', orElse: () => {});
      debugPrint('OTL export ${e['state']} ${e['done'] ?? ''} ${e['total'] ?? ''}');
      if (e['state'] == 'idle' || e['state'] == 'failed') break;
    }
    expect(events.any((e) => e['state'] == 'done'), isTrue);
    engine.call('edit', {
      'patch': {
        'pace': {'rate': 30.0},
        'decisions': {'20': null, '21': null},
      },
    });
    debugPrint('OTL finished');
  }, timeout: const Timeout(Duration(minutes: 10)));
}
