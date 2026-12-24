import 'dart:async';

import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/session.dart' show num_;

/// Answers like the real engine for a set of 100 photos and keeps every command.
class FakeEngine extends Engine {
  final calls = <Json>[];

  /// What a controller on a phone said.
  final pads = <(String?, List<double>, int)>[];
  @override
  void pad(String? name, List<double> axes, int held) => pads.add((name, axes, held));
  final _events = StreamController<Json>.broadcast(sync: true);
  Status now = const Status(duration: 3.3, photo: 10, fov: 80);
  bool opened = false;

  /// Whether the first picture comes at once.
  bool draws = true;
  List<Json> projects = [];

  /// Whether videos can be read and written here.
  Json media = {'ready': true, 'install': null};
  String? fail;

  static const n = 100;
  static Json set({bool card = false}) => {
    'id': 'a', 'camera': 'X5', 'stamp': '20260402_223132', 'count': n, 'interval': 10.0, 'is_360': true, //
    'first_ms': 1775169092000, 'last_ms': 1775170082000, 'width': 5888, 'height': 2944, 'bytes': 1500000000, 'card': card,
  };

  /// What is different about the photos, such as flat ones.
  Json photos = {};

  /// What else the engine says about the project, and about a video or clip.
  Json more = {}, clip = {};

  /// How large a video becomes, and how much is free there. Null is an engine that can't say.
  Json? size = {'bytes': 190000000, 'free': 50000000000};

  /// Damaged photos in a picture that is saved.
  List<int> poor = [];

  /// What the curves say everywhere.
  Json curve = {'yaw': 1.0, 'pitch': 1.0, 'fov': 1.0, 'speed': 1.0, 'track': 1.0};

  /// Whether the AI in-betweener is there.
  bool ai = false;

  /// AI pictures still wanted, and whether making them was stopped.
  int aiWanted = 0;
  bool aiStopped = false;

  Json edit = {
    'name': 'First night',
    'decisions': <String, dynamic>{},
    'threshold': 0.15,
    'align': {
      'on': true, 'mode': 'lock', 'strength': 1.0, 'axes': [1.0, 1.0, 1.0], //
      'anchor': {'kind': 'ground'},
    },
    'light': {'preset': 'starlight', 'strength': 1.0},
    'gap': null,
    'blend': 'crossfade',
    'section': [0, n],
    'pace': {'rate': 30.0},
    'speed': {'enabled': false, 'steps': false, 'points': <Json>[]},
    'takes': <Json>[],
    'ease': 12.0,
    'keys': <Json>[],
    'view': {'projection': 'flat', 'aspect': 0.5625, 'yaw': 0.0, 'pitch': 10.0, 'fov': 80.0, 'level_pitch': 0.0, 'level_roll': 0.0},
    'look': {'exposure': 0.0, 'contrast': 0.0, 'saturation': 0.0, 'warmth': 0.0, 'tint': 0.0, 'shadows': 0.0, 'lut': null, 'lut_amount': 0.0},
    'fx': {
      'star_trails': 0,
      'trail_growing': false,
      'trail_bright': [0.0, 1.0],
      'trail_size': 1.0,
      'trail_sky': true,
      'trail_boost': 1.0,
      'trail_ease': 0,
      'denoise': 0,
      'remove_passing': false,
      'patch_below': 0.0,
      'mount': 'tripod',
      'mount_length': 2.2,
      'mount_turn': 0.0, //
      'mount_fill': 'ground',
      'mount_picture': '',
      'mount_colour': [0.12, 0.12, 0.12],
      'mount_shift': [0.0, 0.0],
      'clock': false,
      'place': '',
      'moon': false,
      'clock_at': 'bottom_left',
      'clock_size': 1.0,
      'clock_date': true, //
      'clock_12h': false, 'clock_shift': 0, 'moon_at': 'bottom_left', 'moon_size': 1.0, 'clock_format': '', 'clock_detail': 'minutes', //
      'clock_smooth': true, 'clock_xy': null, 'moon_xy': null, 'clock_font': '', 'date_size': 0.38,
      'info': <String>[], 'info_at': 'top_left', 'info_xy': null, 'info_size': 1.0, 'spot': null, 'spot_zone': 0.0, //
    },
    'music': {
      'path': null, 'offset': 0.0, 'beats': <double>[], 'loud': <double>[], 'wave': <double>[], 'rise': <double>[], 'mute': false, 'follow': false, //
      'find': <String, dynamic>{
        'hits': true,
        'range': [30.0, 16000.0],
        'sense': 0.5,
        'apart': 0.25,
        'tempo': [60.0, 180.0],
        'own': 0.0,
      },
      'beat': <String, dynamic>{'mode': 'rush', 'every': 1, 'first': 0, 'slow': 0.44, 'fast': 2.6, 'burst': 0.7, 'early': 0.0},
    },
  };
  List<int> review = [20, 40];

  /// Photos that could not be read, and those of them that were only out of reach.
  Set<int> unreadable = {}, away = {};

  void emit(Json e) => _events.add(e);

  static const _whole = {'pace', 'anchor'};
  static void _patch(Json a, Json b) => b.forEach((k, v) {
    if (v == null && int.tryParse(k) != null) {
      a.remove(k);
    } else if (v is Map && a[k] is Map && !_whole.contains(k)) {
      _patch(a[k] as Json, v.cast<String, dynamic>());
    } else {
      a[k] = v;
    }
  });

  List<Json> made(String op) => calls.where((c) => c['op'] == op).toList();

  @override
  Stream<Json> get events => _events.stream;

  @override
  dynamic call(String op, [Json args = const {}]) {
    calls.add({'op': op, ...args});
    if (fail != null) {
      final f = fail!;
      fail = null;
      throw EngineError(f);
    }
    List<double> flat(double v) => List.filled(n, v);
    switch (op) {
      case 'media':
        return media;
      case 'projects':
        return projects;
      case 'open':
        opened = true;
        emit({'event': 'opened'});
        if (draws) now = Status(t: now.t, duration: now.duration, photo: now.photo, rate: now.rate, yaw: now.yaw, pitch: now.pitch, roll: now.roll, fov: now.fov, flags: now.flags, drawn: now.drawn + 1);
        emit({'event': 'ready'});
      case 'close':
        opened = false;
      case 'project' when !opened:
        throw EngineError('No timelapse is open.');
      case 'project':
        return {
          'edit': edit, 'set': {...set(), ...photos}, 'undo': true, 'redo': false, 'ready': n, 'busy': false, 'cache': 'nowhere', 'gap_auto': 'blend', //
          'review': review, 'duration': 3.3, 'rate': 30.0, 'pictures': n, 'closed_gaps': 0, 'ai': ai, 'ai_wanted': aiWanted, 'ai_stopped': aiStopped,
          'gaps': [
            {'at': 50, 'len': 2, 'filled': true, 'how': (edit['gaps'] as Map?)?['50']},
          ],
          ...more,
        };
      case 'frames':
        return {
          for (final k in ['luma', 'sky', 'ground', 'sharp', 'gain', 'pitch', 'yaw', 'roll', 'match', 'fix_pitch', 'fix_yaw', 'fix_roll', 'light_flicker', 'light_trend'])
            k: flat(1),
          'light_recipe': {'from': -60.0, 'to': -2.0, 'window': 4, 'trend': 'none', 'follow': 12.0, 'limit': 2.5, 'colour': true},
          'used': [for (var i = 0; i < n; i++) i != n - 1 && !unreadable.contains(i)],
          'away': [...away],
          'time': [for (var i = 0; i < n; i++) 1775169092000 + i * 10000],
          'verdicts': [
            for (var i = 0; i < n; i++)
              unreadable.contains(i)
                  ? {'state': 'out', 'reason': 'unreadable'}
                  : review.contains(i)
                  ? {'state': 'review', 'reason': 'brighter', 'amount': 0.3}
                  : i == n - 1
                  ? {'state': 'out', 'reason': 'black'}
                  : {'state': 'good'},
          ],
          'errors': <String, dynamic>{},
        };
      case 'curves':
        final k = args['n'] as int;
        return {
          for (final c in curve.entries) c.key: List.filled(k, c.value),
        };
      case 'edit':
        _patch(edit, (args['patch'] as Map).cast<String, dynamic>());
        emit({'event': 'edited', 'frames': true});
      case 'remote' when args['on'] == true:
        return {
          'url': 'http://192.168.1.20:5000/0123456789abcdef0123456789abcdef',
          'qr': [
            for (var y = 0; y < 33; y++) [for (var x = 0; x < 33; x++) (x + y).isEven],
          ],
        };
      // A corner is the spot itself, scaled: round from x, down from y.
      case 'point_at':
        return [num_(args['x']) * 360 - 180, num_(args['y']) * 90];
      case 'outline_spots':
        return [
          for (final c in ((edit['fx'] as Map)['mount_outline'] as List?) ?? const []) [(num_(c[0]) + 180) / 360, num_(c[1]) / 90],
        ];
      case 'overlay_boxes':
        final fx = edit['fx'] as Map;
        final k = num_(fx['clock_size'], 1).toDouble();
        final at = (fx['clock_xy'] as List?)?.cast<num>() ?? [0.06, 0.8];
        final (w, h) = (0.3 * k, 0.08 * k);
        final x = at[0] < 0.34 ? at[0] : (at[0] > 0.66 ? at[0] - w : at[0] - w / 2);
        final y = at[1] < 0.5 ? at[1] : at[1] - h;
        return {
          'clock': fx['clock'] == true || '${fx['place']}'.isNotEmpty ? [x, y, w, h] : null,
          'moon': fx['moon'] == true ? [0.8, 0.05, 0.08, 0.045] : null,
        };
      case 'fonts':
        return [
          {'name': 'Arial', 'path': r'C:\Windows\Fonts\arial.ttf'},
        ];
      case 'video_info':
        if ((args['path'] as String).endsWith('short.OSV')) {
          return {
            'kind': 'osv',
            'frames': 12,
            'fps': 0.2,
            'w': 7680,
            'h': 3840,
            'interval_s': 5.0,
            'guessed': true,
            'start': '2026-09-24 22:06',
            'bytes_per_photo': 10500000,
            'free': 5000000000,
            ...clip,
          };
        }
        if ((args['path'] as String).toLowerCase().endsWith('.osv')) {
          return {'kind': 'osv', 'frames': 1674, 'fps': 0.2, 'w': 7680, 'h': 3840, 'interval_s': 5.0, 'start': '2026-09-24 22:06', 'bytes_per_photo': 10500000, 'free': 5000000000, ...clip};
        }
        return {'kind': 'video', 'frames': 300, 'fps': 30.0, 'w': 3840, 'h': 1920, 'free': 50000000000};
      case 'export_size':
        return size ?? (throw EngineError('unknown command export_size'));
      case 'save_picture':
        return {'path': r'C:\v\First night.jpg', 'w': args['w'], 'h': args['h'], 'poor': poor};
      case 'picture':
        return {'file': 'nowhere/${args['kind']}.jpg', 'w': 100, 'h': 50};
      case 'info':
        return {'gpu': 'A card', 'backend': 'Dx12', 'root': 'nowhere'};
      case 'gap_look':
        return {
          'files': {'blend': 'nowhere/b.jpg', 'motion': 'nowhere/m.jpg', if (ai) 'ai': 'nowhere/a.jpg'},
        };
      case 'colours':
        return {
          for (final c in ['r', 'g', 'b', 'l']) c: [for (var i = 0; i < 64; i++) i < 8 ? 1.0 : 0.2],
          'dark': 0.04, 'bright': 0.0, 'median': 0.12, //
        };
      case 'auto_look':
        return {'exposure': 1.2, 'contrast': 0.1, 'saturation': 0.05, 'warmth': 0.2, 'tint': -0.05, 'shadows': 0.1};
      case 'exclude_review':
        review = [];
        emit({'event': 'edited', 'frames': true});
    }
    return null;
  }

  @override
  Future<dynamic> callSlow(String op, [Json args = const {}]) async => call(op, args);
  @override
  void look(double yaw, double pitch, double roll, double fov) {
    calls.add({'op': 'look', 'yaw': yaw, 'pitch': pitch, 'fov': fov});
    now = Status(duration: now.duration, photo: now.photo, yaw: yaw, pitch: pitch, fov: fov, flags: now.flags | 4);
  }

  @override
  Status status() => now;
  @override
  Future<int?> texture() async => null;
  @override
  void tick() {}
  @override
  void stop() => calls.add({'op': 'stop'});
}
