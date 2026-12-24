/// Videos and camera clips on their way to become photos, one after the other.
library;

import 'package:flutter/foundation.dart';

import 'engine.dart';
import 'session.dart';
import 'style.dart';

/// Whether it is a clip of an Osmo camera, with two lenses to join.
bool isClip(String path) => path.toLowerCase().endsWith('.osv');

/// One picture in how many is kept to begin with: all of a timelapse, few of an ordinary video.
int keepOf(double interval) => interval > 0 && interval < 0.4 ? 30 : 1;

/// How far an import is, in words.
String importSays(Json v) {
  final (left, total) = (num_(v['left']), v['total']);
  return '${v['items'] == null ? '' : 'Clip ${v['item']} of ${v['items']}. '}'
      '${isClip('${v['path']}') ? 'Joining the two lenses' : 'Reading the video'}'
      '${total == null ? '' : ', ${v['done']} of $total'}'
      '${left < 1 ? '' : ', about ${roughly(left)} left'}';
}

/// How it goes is in [Session.video]: `running`, or how the last one ended, with a `message` when
/// there is something to read.
class Imports {
  Imports(this.s);
  final Session s;

  /// Whether the window of the import that goes on is open. It says everything itself.
  final shown = ValueNotifier(false);

  /// What is asked of the engine. The first one is being read.
  final _list = <Json>[];
  Json? _last;
  int _asked = 0, _made = 0;
  final _said = <String>[];
  bool _stopping = false;

  /// When the first news of this one came, and how many photos there were.
  (DateTime, double)? _since;

  /// Whether this one is being read or waits for its turn.
  bool has(String path) => _list.any((j) => j['path'] == path);

  void add(List<Json> more) {
    final idle = _list.isEmpty;
    if (idle) {
      _asked = _made = 0;
      _said.clear();
    }
    final fresh = [for (final j in more) if (!has(j['path'] as String)) j];
    _list.addAll(fresh);
    _asked += fresh.length;
    if (idle) _next();
    s.refreshScreens();
  }

  /// Stops the one being read, and forgets those that wait behind it.
  void stop() {
    _stopping = true;
    while (_list.length > 1) {
      _list.removeLast();
      _asked--;
    }
    s.run('import_video_stop');
  }

  /// What the last ones had to say was read.
  void seen() {
    if (s.video.value['state'] != 'running') s.video.value = const {};
  }

  void _say(String what) => _said.add(_asked > 1 && _list.isNotEmpty ? '${'${_list.first['path']}'.split(RegExp(r'[\\/]')).last}: $what' : what);

  Json get _which => _list.isEmpty ? const {} : {'path': _list.first['path'], if (_asked > 1) ...{'item': _asked - _list.length + 1, 'items': _asked}};

  void _next() {
    while (_list.isNotEmpty) {
      try {
        s.engine.call('import_video', _list.first);
        _since = null;
        // Said before the first photo is there, which takes a while: a phone lets the app work with
        // its screen off only when it hears of the work before.
        s.video.value = {'state': 'running', ..._which};
        return;
      } on EngineError catch (e) {
        _say(e.message);
        _last = _list.removeAt(0);
      }
    }
    _end();
  }

  void heard(Json e) {
    switch (e['state']) {
      case 'running':
        s.video.value = {...e, 'left': _left(num_(e['done']), num_(e['total'])), ..._which};
        return;
      case 'failed':
        _say(e['message'] as String);
      case 'done':
        _made++;
        final (made, wanted) = (e['made'] as int?, e['wanted'] as int?);
        if (made != null && wanted != null && made < wanted - 2) _say('Only ${thousands(made)} of ${thousands(wanted)} photos could be read. The clip may be damaged, or the card came loose.');
        if (e['dim'] == true) _say('This clip is too dark to line up its two lenses well. Import a daylight clip from the same camera once, then this one again.');
      default:
        if (_stopping || _asked < 2) {
          // It does not count. What was asked for since then still gets its turn.
          _stopping = false;
          String? path;
          if (_list.isNotEmpty) {
            path = _list.removeAt(0)['path'] as String;
            _asked--;
          }
          if (_list.isNotEmpty) return _next();
          if (_said.isNotEmpty) return _end();
          s.video.value = {...e, 'path': ?path};
          return;
        }
        // It ended by itself. The others need not.
        _say('It could not be finished.');
    }
    _stopping = false;
    _last = _list.isEmpty ? null : _list.removeAt(0);
    _list.isEmpty ? _end() : _next();
  }

  void _end() {
    final (one, none) = (_asked < 2, _made == 0);
    final ready = one ? 'The photos are ready, under Recent.' : (none ? 'None of the $_asked clips could be imported.' : '$_made of $_asked clips are ready, under Recent.');
    final message = _said.isEmpty ? null : [if (!one) ready, ..._said].join('\n');
    s.video.value = {'state': none ? 'failed' : 'done', 'message': ?message, if (one) 'path': ?_last?['path'] else 'items': _asked};
    // The start page and the import's own window keep showing a message.
    if (message == null || s.model != null) s.notice.value = one && none ? message : ready;
    _asked = _made = 0;
    _said.clear();
  }

  /// Seconds left, from how fast it went since the first photo.
  double _left(double done, double total) {
    final now = DateTime.now();
    final (at, from) = _since ??= (now, done);
    final took = now.difference(at).inMilliseconds / 1000;
    return done > from && took > 3 ? took / (done - from) * (total - done) : 0;
  }
}
