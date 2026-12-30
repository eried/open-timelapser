/// What the screens show and the actions they offer, on top of the engine.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/scheduler.dart';

import 'controller.dart' show Phone;
import 'device.dart';
import 'engine.dart';
import 'imports.dart';

double num_(dynamic v, [double or = 0]) => v is num ? v.toDouble() : or;
double log2(double v) => math.log(v) / math.ln2;
double exp2(double v) => math.pow(2, v).toDouble();

class Take {
  Take(Json j)
    : id = j['id'] as int,
      name = j['name'] as String,
      enabled = j['enabled'] as bool,
      smoothing = num_(j['smoothing']),
      useSpeed = j['use_speed'] as bool,
      from = num_(j['from']),
      to = num_(j['to']),
      speed = num_(j['speed'], 1),
      adjust = (j['adjust'] as Json?) ?? const {},
      join = (j['join'] as String?) ?? 'replace',
      strength = num_(j['strength'], 1),
      aurora = j['aurora'] as Json?,
      length = num_(j['length']);
  final int id;
  final String name;

  /// How it joins the moves below: replace, mix or add.
  final String join;
  final double strength;
  final bool enabled, useSpeed;
  final double smoothing, from, to, speed;

  /// How it follows the aurora, for a move that was found that way.
  final Json? aurora;

  /// Changes made after recording, as the engine keeps them.
  final Json adjust;

  /// Photos the recording covers before trimming.
  final double length;
  double get shift => num_(adjust['shift']);
  List<double> get trim => [
    for (final v in (adjust['trim'] as List?) ?? const [0, 0]) num_(v),
  ];

  /// Where the recording starts on the timeline, before trimming.
  double get rawFrom => from - trim[0];
}

/// The open project as the engine last described it.
class Model {
  Model(this.raw)
    : edit = raw['edit'] as Json,
      set = raw['set'] as Json,
      takes = [for (final t in raw['edit']['takes'] as List) Take(t as Json)],
      review = List<int>.from(raw['review'] as List);
  final Json raw, edit, set;
  final List<Take> takes;
  final List<int> review;

  int get count => set['count'] as int;
  bool get is360 => set['is_360'] as bool;

  /// Width over height of the photos.
  double get photoAspect => num_(set['width'], 2) / math.max(1, num_(set['height'], 1));

  /// How many degrees a flat photo sees along its longer side.
  double get photoFov => num_(set['fov'], 65);
  bool get busy => raw['busy'] as bool;

  /// Whether AI in-betweens can be made here.
  bool get ai => raw['ai'] == true;
  int get ready => raw['ready'] as int;
  String? get problem => raw['problem'] as String?;
  double get duration => num_(raw['duration']);
  double get rate => num_(raw['rate'], 30);
  String get name => edit['name'] as String;
  String get cache => raw['cache'] as String;
  Json get view => edit['view'] as Json;
  Json get align => edit['align'] as Json;
  Json get light => edit['light'] as Json;
  Json get look => edit['look'] as Json;
  Json get fx => edit['fx'] as Json;
  Json get music => edit['music'] as Json;
  Json get speed => edit['speed'] as Json;
  List<Json> get keys => List<Json>.from(edit['keys'] as List);
  int get from => (edit['section'] as List)[0] as int;
  int get to => (edit['section'] as List)[1] as int;
  Json get decisions => edit['decisions'] as Json;

  /// How a gap is filled that has no choice of its own.
  String get gapWay => (edit['gap'] ?? (ai ? 'ai' : raw['gap_auto'])) as String? ?? 'blend';

  /// Whether a photo lies in the trimmed part.
  bool inside(int i) => i >= from && i < to;

  String thumb(int i) => '$cache/t${'$i'.padLeft(5, '0')}.jpg';
  String preview(int i) => '$cache/p${'$i'.padLeft(5, '0')}.jpg';
}

/// Per-photo measurements.
class Frames {
  Frames(Json j)
    : luma = _col(j['luma']),
      sky = _col(j['sky']),
      ground = _col(j['ground']),
      sharp = _col(j['sharp']),
      gain = _col(j['gain']),
      pitch = _col(j['pitch']),
      yaw = _col(j['yaw']),
      roll = _col(j['roll']),
      match = _col(j['match']),
      lightFlicker = _col(j['light_flicker'] ?? const []),
      lightTrend = _col(j['light_trend'] ?? const []),
      lightRecipe = (j['light_recipe'] as Json?) ?? const {},
      fixPitch = _col(j['fix_pitch'] ?? const []),
      fixYaw = _col(j['fix_yaw'] ?? const []),
      fixRoll = _col(j['fix_roll'] ?? const []),
      used = List<bool>.from(j['used'] as List),
      time = List<int>.from(j['time'] as List),
      verdicts = List<Json>.from(j['verdicts'] as List),
      away = {...List<int>.from((j['away'] as List?) ?? const [])},
      errors = j['errors'] as Json;
  static Float32List _col(dynamic v) => Float32List.fromList([for (final x in v as List) num_(x)]);
  final Float32List luma, sky, ground, sharp, gain, pitch, yaw, roll, match;

  /// The light's two steps as factors, and the recipe that made them.
  final Float32List lightFlicker, lightTrend;
  final Json lightRecipe;

  /// The turn each photo gets to steady it, in degrees.
  final Float32List fixPitch, fixYaw, fixRoll;
  final List<bool> used;
  final List<int> time;
  final List<Json> verdicts;
  final Json errors;

  /// Photos that could not be got at, as on a card that is not there. They are not damaged.
  final Set<int> away;
}

class Curves {
  Curves(Json j)
    : yaw = Frames._col(j['yaw']),
      pitch = Frames._col(j['pitch']),
      fov = Frames._col(j['fov']),
      speed = Frames._col(j['speed']),
      track = Frames._col(j['track'] ?? j['speed']);

  /// The whole speed, and what the Timing lane alone makes of it.
  final Float32List yaw, pitch, fov, speed, track;
}

/// AI pictures being made in the background.
class AiState {
  const AiState({this.running = false, this.done = 0, this.total = 0});
  final bool running;
  final int done, total;
}

class ExportState {
  const ExportState({
    this.running = false,
    this.progress = 0,
    this.left = 0,
    this.item = 1,
    this.items = 1,
    this.done = const [],
    this.failed = const [],
    this.cancelled = false,
    this.note,
  });
  final bool running, cancelled;

  /// What is being done before or after the pictures, if anything.
  final String? note;
  final double progress, left;
  final int item, items;
  final List<Json> done;
  final List<String> failed;

  /// How far all of them are, 0 to 1.
  double get overall => ((item - 1 + progress) / math.max(1, items)).clamp(0, 1);

  /// Nothing is being made, and nothing waits to be looked at.
  bool get idle => !running && done.isEmpty && failed.isEmpty;
}

class Session extends ChangeNotifier {
  Session(this.engine, {TickerProvider? vsync}) {
    _sub = engine.events.listen(_event);
    _ticker = vsync?.createTicker(_beat);
    projects = List<Json>.from(engine.call('projects') as List);
  }

  final Engine engine;
  late final StreamSubscription<Json> _sub;
  Ticker? _ticker;

  List<Json> projects = [];
  List<Json>? sets;

  /// Files the last look found that make no timelapse, by their endings.
  Map<String, int> others = const {};

  /// Osmo camera clips found by the last look, each turned into photos on request.
  List<Json> clips = const [];

  /// How many more there were that the camera could not finish. Those can't be read.
  int cutOff = 0;
  bool scanning = false;
  final strips = <String, List<String>>{};

  Model? model;
  Frames? frames;
  Curves? curves;

  /// Anything the user should read. Cleared when shown.
  final notice = ValueNotifier<String?>(null);

  /// More about the next notice, shown only when asked for. Set before [notice].
  String? noticeDetail;

  /// A button for the next notice: its words, and what it does. Set before [notice].
  (String, VoidCallback)? noticeAction;
  final status = ValueNotifier(const Status());
  final export = ValueNotifier(const ExportState());
  final ai = ValueNotifier(const AiState());

  /// The window that shows the export is open. How it ends is told elsewhere when it is not.
  bool exportOpen = false;

  /// Finished videos on a phone, and their address in its gallery.
  final gallery = <String, Future<String?>>{};

  /// The last news about a video being turned into photos.
  final video = ValueNotifier<Json>(const {});
  late final imports = Imports(this);

  /// The settings of the song are on the screen, so a phone shows the song from near.
  final nearSong = ValueNotifier(false);

  /// Whether a phone is connected and steering.
  final phone = ValueNotifier(false);

  /// The name of the game controller in use, or null.
  final pad = ValueNotifier<String?>(null);


  /// Draws how each photo is turned to steady it, over the picture.
  final showSteady = ValueNotifier(false);

  /// Work that is lost when the app is closed now, or null. Copying photos goes on next time.
  String? get lost => export.value.running
      ? 'A video is still being made.'
      : video.value['state'] == 'running'
      ? 'A clip is still being turned into photos.'
      : null;

  /// Short text about background work, or null.
  String? working;
  bool cardGone = false;

  /// Pictures drawn before this project was opened, until one of its own is.
  int? _drawnBefore;

  /// The picture this project opens with, saved when it was closed.
  String? first;

  /// Nothing of this project has been drawn yet, so the picture is black or an old one.
  bool loading(Status st) {
    if (st.drawn != _drawnBefore) _drawnBefore = null;
    return _drawnBefore != null;
  }

  int? selectedTake;
  Json compare = const {'mode': 'off'};

  // --- engine events ---------------------------------------------------------

  void _event(Json e) {
    // What follows a change is about the project as it is after it.
    if (_stale && e['event'] != 'edited') _read();
    switch (e['event']) {
      case 'awake':
        // Steered from outside the window. The next beats show what came of it.
        return poke();
      case 'sets':
        scanning = false;
        sets = List<Json>.from(e['sets'] as List);
        others = (e['others'] as Map?)?.cast<String, int>() ?? const {};
        // A look at folders lists clips; the sets made by an import come without them.
        if (e.containsKey('clips')) {
          clips = List<Json>.from(e['clips'] as List);
          cutOff = e['cut_off'] as int? ?? 0;
        }
        for (final s in sets!) {
          run('strip', {'set': s['id']});
        }
      case 'strip':
        strips[e['set'] as String] = List<String>.from(e['files'] as List);
      case 'projects':
        projects = List<Json>.from(engine.call('projects') as List);
      case 'opened':
        final id = (engine.call('project') as Json)['id'];
        first = projects.where((p) => p['id'] == id).firstOrNull?['first'] as String?;
        _drawnBefore = engine.status().drawn;
        compare = const {'mode': 'off'};
        selectedTake = null;
        _read(all: true);
      case 'progress':
        final (done, total) = (e['done'] as int, e['total'] as int);
        working = done < total ? 'Reading photos, $done of $total' : null;
        _read(all: true);
      case 'aligning':
        final (done, total) = (e['done'] as int, e['total'] as int);
        working = done < total ? 'Aligning, $done of $total' : null;
      case 'ready':
        working = null;
        _read(all: true);
      case 'edited':
        // One slider can bring many of these between two frames. The next one shows them all.
        _stale = _untold = true;
        _staleFrames |= e['frames'] == true;
        _nextFrame();
        return poke();
      case 'card_gone':
        cardGone = true;
      case 'card_back':
        cardGone = false;
      case 'moving':
        working = 'Clearing the card, ${e['done']} of ${e['total']}';
      case 'moved':
        working = null;
        final (moved, locked, other) = (e['moved'] as int, e['locked'] as int? ?? 0, e['other'] as int? ?? 0);
        final said = [
          if (moved > 0) '$moved photos moved. The card is free of them.',
          if (locked > 0) '$locked stayed on the card, because it is locked or read-only.',
          if (other > 0) '$other stayed on the card, because their copies are not the same.',
        ].join(' ');
        if (said.isNotEmpty) notice.value = said;
      case 'take':
        if (e['message'] != null) {
          notice.value = e['message'] as String;
        } else {
          selectedTake = model?.takes.lastOrNull?.id;
        }
      case 'tool':
        helping.remove(e['name']);
        working = null;
        if (e['message'] != null) notice.value = e['message'] as String;
      case 'trouble':
        notice.value = e['message'] as String;
      case 'remote':
        phone.value = e['linked'] == true;
      case 'pad':
        pad.value = e['name'] as String?;
      case 'export':
        _exportEvent(e);
      case 'import_video':
        imports.heard(e);
      case 'ai':
        switch (e['state']) {
          case 'running':
            ai.value = AiState(running: true, done: e['done'] as int, total: e['total'] as int);
          case 'failed':
            final why = (e['message'] as String).trim();
            noticeDetail = e['detail'] as String?;
            notice.value = 'AI in-betweens could not be made. $why${why.endsWith('.') ? '' : '.'} Motion is shown instead.';
          default:
            ai.value = const AiState();
            _read();
        }
    }
    // Reading may still report for a moment after its project was closed.
    if (model == null) working = null;
    notifyListeners();
    poke();
  }

  void _exportEvent(Json e) {
    final o = export.value;
    ExportState next({bool running = true, double progress = 0, double left = 0, List<Json>? done, List<String>? failed, bool cancelled = false, String? note}) => ExportState(
      running: running,
      progress: progress,
      left: left,
      item: (e['item'] as int?) ?? o.item,
      items: (e['items'] as int?) ?? o.items,
      done: done ?? o.done,
      failed: failed ?? o.failed,
      cancelled: cancelled || o.cancelled,
      note: note,
    );
    export.value = switch (e['state']) {
      'preparing' => next(progress: num_(e['done']) / math.max(1, num_(e['total'])), note: e['note'] as String? ?? 'Making AI in-betweens, ${e['done']} of ${e['total']}'),
      'running' => next(progress: num_(e['done']) / math.max(1, num_(e['total'])), left: num_(e['left']), note: e['note'] as String?),
      'done' => next(progress: 1, done: [...o.done, e['report'] as Json]),
      'failed' => next(failed: [...o.failed, e['message'] as String]),
      'cancelled' => next(cancelled: true),
      _ => next(running: false, progress: 1),
    };
    // The gallery shows a video only once it was told of it, so that never waits for a window.
    if (e case {'state': 'done', 'report': {'path': final String path}} when onPhone) gallery[path] = madeVideo(path);
    if (!export.value.running && !exportOpen) _ended(export.value);
  }

  /// Tells how an export ended whose window is closed. Its results wait there.
  void _ended(ExportState x) {
    if (x.idle) {
      // Cancelled, by the user who knows it.
      export.value = const ExportState();
      return;
    }
    final path = x.done.lastOrNull?['path'] as String?;
    if (path != null) {
      noticeAction = onPhone ? ('Share', () => gallery[path]?.then((a) => a == null ? null : shareVideo(a))) : ('Show file', () => showVideo(path));
    }
    final text = [
      if (x.done.length == 1) '${path!.split(RegExp(r'[/\\]')).last} is ready.',
      if (x.done.length > 1) '${x.done.length} videos are ready.',
      if (x.failed.isNotEmpty) '${x.done.isEmpty ? 'The video' : 'One video'} could not be made. ${x.failed.first}',
    ].join(' ');
    notice.value = text;
    if (SchedulerBinding.instance.lifecycleState case final now? when now != AppLifecycleState.resumed) tellOutside(text);
  }

  /// Changed by hand, the speed is no longer made from the song, and that is said once.
  void _letGo(Model? was, Model now) {
    final hand = was != null && was.music['follow'] == true && now.music['follow'] != true && was.music['path'] == now.music['path'];
    // Undo and the switch itself do the same on purpose.
    if (!hand || now.raw['redo'] == true || jsonEncode(was.speed['points']) == jsonEncode(now.speed['points'])) return;
    noticeAction = ('Follow again', () => edit({
      'music': {'follow': true},
    }));
    notice.value = 'The speed is yours now and no longer follows the song.';
  }

  void _read({bool all = false}) {
    all |= _staleFrames;
    _stale = _staleFrames = false;
    try {
      final before = model;
      model = Model(engine.call('project') as Json);
      _letGo(before, model!);
      if (all || frames == null || model!.problem != null) {
        // With every photo left out there is a problem, and these are how one comes back.
        final f = Frames(engine.call('frames') as Json);
        frames = f.used.isEmpty ? null : f;
      }
      if (model!.problem == null) curves = Curves(engine.call('curves', {'n': 600}) as Json);
    } on EngineError {
      model = null;
      frames = null;
      curves = null;
    }
  }

  // --- once per frame ------------------------------------------------------------

  /// The project changed since it was read, and its photos' numbers with it, and the screen does
  /// not know of it yet.
  bool _stale = false, _staleFrames = false, _untold = false;

  /// The newest step of a drag, waiting for the next frame. Nobody would see those before it.
  (String, Json, String)? _step;

  /// A step went out since the last frame, so the next ones wait.
  bool _stepped = false;
  bool _framed = false, _over = false;

  void _nextFrame() {
    if (_framed) return;
    _framed = true;
    SchedulerBinding.instance.scheduleFrameCallback((_) {
      _framed = false;
      if (_over) return;
      _stepped = _step != null;
      if (_stepped) {
        sendStep();
        _stale = _untold = true;
        _nextFrame();
      }
      if (!_untold) return;
      _untold = false;
      if (_stale) _read();
      notifyListeners();
    });
  }

  /// The project as it is by now, for a press that can't wait for the next frame.
  Model? get newest {
    sendStep();
    if (_stale) _read();
    return model;
  }

  /// Sends the step that still waits, if any. Everything else that is sent goes after it.
  void sendStep() {
    final step = _step;
    if (step == null) return;
    _step = null;
    _run(step.$1, step.$2);
  }

  /// One step of a drag. The first goes out at once.
  void _drag(String op, Json args, String label) {
    if (_stepped) {
      if (_step case (_, final before, final l)? when l != label || !_covers(args, before)) sendStep();
      _step = (op, args, label);
    } else {
      run(op, args);
      _stepped = true;
    }
    _nextFrame();
  }

  /// Whether [b] sets all that [a] does, so [a] need not be sent.
  static bool _covers(Map<dynamic, dynamic> b, Map<dynamic, dynamic> a) =>
      a.entries.every((e) => b.containsKey(e.key) && (e.value is! Map || b[e.key] is! Map || _covers(b[e.key] as Map, e.value as Map)));

  // --- the beat of the screen --------------------------------------------------

  /// Since when nothing changed, in the time of the ticker.
  Duration? _quiet;

  /// Keeps the preview and the playhead moving. Stops by itself when all is still.
  void poke() {
    _quiet = null;
    final t = _ticker;
    if (t != null && !t.isActive) t.start();
  }

  /// The move being recorded: where it started and where it pointed since.
  double? recFrom;
  final recPath = <(double, double, double)>[];

  void _beat(Duration now) {
    engine.tick();
    final s = engine.status();
    if (s.recording) {
      if (!status.value.recording) {
        recFrom = s.photo;
        recPath.clear();
      }
      if (recPath.isEmpty || recPath.last.$1 != s.photo) recPath.add((s.photo, s.yaw, s.pitch));
    } else if (recFrom != null) {
      recFrom = null;
      recPath.clear();
      // Afterwards the move can be watched in peace.
      follow(false);
    }
    if (!s.same(status.value) || s.playing || s.recording) _quiet = null;
    // Told only when there is something new, or the screen is built again for nothing.
    if (!s.same(status.value) || s.drawn != status.value.drawn) status.value = s;
    // Longer than a picture waits for its photo, on fast screens too.
    if (now - (_quiet ??= now) > const Duration(seconds: 1)) _ticker?.stop();
  }

  // --- actions -----------------------------------------------------------------

  /// Runs a command and shows its error, if any. Returns null on error.
  dynamic run(String op, [Json args = const {}]) {
    sendStep();
    return _run(op, args);
  }

  dynamic _run(String op, Json args) {
    try {
      final r = engine.call(op, args);
      poke();
      return r;
    } on EngineError catch (e) {
      notice.value = e.message;
      return null;
    }
  }

  /// Changes the project. Changes with the same [label] in a row, such as the steps of a slider,
  /// are one step for undo.
  void edit(Json patch, {String? label}) => label == null ? run('edit', {'patch': patch}) : _drag('edit', {'patch': patch, 'label': label}, label);

  /// Changes a recorded move. Dragging it in its lane and its sliders come in steps, as above.
  void tune(int take, Json change) {
    final args = {'id': take, ...change};
    change.keys.any(const {'adjust', 'smoothing', 'strength', 'aurora'}.contains) ? _drag('take', args, 'take $take') : run('take', args);
  }

  /// Marks the end of a drag, so the next one is its own undo step.
  void settle() => run('settle');

  void scan(List<String> folders) {
    scanning = true;
    sets = null;
    clips = const [];
    cutOff = 0;
    strips.clear();
    notifyListeners();
    run('scan', {'folders': folders});
  }

  /// The phone's Back: ends or closes what is on top, then the project.
  void back() {
    if (status.value.recording) return leave();
    if (outlining.value) return endOutline();
    managerOpen ? showManager(false) : leave();
  }

  /// Goes back to all projects. While a move is recorded this ends it instead, as it is easily pressed by accident.
  void leave() => status.value.recording ? toggleRecord() : closeProject();

  /// Why the open project could not be saved when it was to be closed. Asked about by the editor.
  final unsaved = ValueNotifier<String?>(null);

  void closeProject({bool anyway = false}) {
    follow(false);
    sendStep();
    _rest?.cancel();
    try {
      engine.call('close', {if (anyway) 'anyway': true});
    } on EngineError catch (e) {
      unsaved.value = e.message;
      return;
    }
    unsaved.value = null;
    helping.clear();
    outlining.value = false;
    peek.value = null;
    model = null;
    frames = null;
    curves = null;
    working = null;
    cardGone = false;
    thumbs.clear();
    projects = List<Json>.from(engine.call('projects') as List);
    notifyListeners();
  }

  /// The colours Auto last worked out, so the Colour panel can show Auto as chosen.
  Json? autoLook;

  /// The photo manager, open beside the picture.
  bool managerOpen = false;

  /// The photo the manager scrolls to and picks, when opened from the timeline.
  int? managerPhoto;

  /// The one photo picked in the manager, until the playhead goes elsewhere. X is about this one.
  int? managerPick;

  /// A photo that is not in the video, looked at by itself until the playhead goes elsewhere.
  final peek = ValueNotifier<int?>(null);

  /// Set by the open manager: goes on by photos and rows of its list. False when it lists none.
  bool Function(int photos, int rows)? managerWalk;

  /// The panel asked for from the timeline, by name.
  final panelAsked = ValueNotifier<String?>(null);

  /// The setting to scroll to and light up for a moment, by name.
  final found = ValueNotifier<String?>(null);

  /// Opens the switch of the correction drawn on the picture.
  void showCorrection() {
    if (managerOpen) showManager(false);
    found.value = 'correction';
    panelAsked.value = 'steady';
  }

  /// Which photos the manager shows when asked from elsewhere: all, review, out or gaps.
  String managerShow = 'all';
  int managerAsked = 0;
  void showManager(bool on, {String? show, int? photo}) {
    managerOpen = on;
    if (!on) peek.value = null;
    managerPhoto = photo;
    if (show != null) {
      managerShow = show;
      managerAsked++;
    }
    notifyListeners();
  }

  /// The manager's own filter changed: counts that open it on those photos follow.
  void managerFilter(String show) {
    managerShow = show;
    notifyListeners();
  }

  /// While the Effects panel is open, the clock and moon can be dragged on the picture.
  final arranging = ValueNotifier(false);

  /// Drawing the mount's outline on the preview, looking straight down.
  final outlining = ValueNotifier(false);

  void startOutline() {
    final m = model;
    if (m == null) return;
    if (m.view['projection'] != 'full') {
      final now = engine.status();
      look(now.yaw, -90, 110);
    }
    outlining.value = true;
  }

  /// The view stays looking down, to see the result; Back to the move returns.
  void endOutline() {
    settle();
    outlining.value = false;
  }

  /// After looking around: glide back to the move instead of keeping the change for this moment.
  final snapBack = ValueNotifier(false);

  /// A look-around that changes only this moment. Lost on play and seek unless kept as a keyframe.
  bool get changingMoment {
    final (m, st) = (model, status.value);
    return st.looking && !st.recording && m != null && (m.takes.any((t) => t.enabled) || m.keys.isNotEmpty);
  }

  void togglePlay() {
    // Playing shows the planned move, not where the phone points.
    if (!status.value.recording) follow(false);
    if (changingMoment) stopLooking();
    managerPick = peek.value = null;
    run('play', {'on': !status.value.playing});
  }

  void seekPhoto(double f) {
    managerPick = peek.value = null;
    if (changingMoment) stopLooking();
    run('seek_photo', {'f': f});
  }

  /// Turning this phone turns the view, as a phone linked to a computer does.
  final following = ValueNotifier(false);
  StreamSubscription<List<double>>? _held;

  void follow(bool on) {
    if (on == following.value) return;
    following.value = on;
    _held?.cancel();
    _held = null;
    if (!on) {
      run('steer', {'aim': false});
      return;
    }
    if (status.value.playing && !status.value.recording) run('play', {'on': false});
    run('steer', {'aim': true});
    _held = Phone.held.listen(
      (q) {
        run('steer', {'q': q});
      },
      onError: (Object e) {
        notice.value = 'This phone can\'t tell how it is held.';
        follow(false);
      },
    );
  }

  /// A finger on the picture while the phone is turned: moves and zooms on top of that.
  void nudge(double dx, double dy, double zoom) => run('steer', {
    'drag': [dx, dy],
    if (zoom != 1) 'zoom': zoom,
  });

  void setRate(double v) => run('rate', {'v': v});

  void toggleRecord() {
    final on = !status.value.recording;
    if (on && compare['mode'] != 'off') setCompare(const {'mode': 'off'});
    run('record', {'on': on});
  }

  void setCompare(Json how) {
    compare = how;
    run('compare', {'how': how});
    notifyListeners();
  }

  /// Looks somewhere else. Recorded while recording.
  void look(double yaw, double pitch, double fov, [double roll = 0]) {
    engine.look((yaw + 180) % 360 - 180, pitch.clamp(-720, 720), roll, fov.clamp(2, 170));
    poke();
  }

  /// Zooms the view from the keyboard: below 1 is closer. Kept like a wheel zoom.
  void zoomBy(double k) {
    final n = engine.status();
    look(n.yaw, n.pitch, n.fov * k);
    final m = model;
    if (m == null || m.keys.isNotEmpty || m.takes.any((t) => t.enabled)) return;
    lookEnded(more: true);
    _rest?.cancel();
    _rest = Timer(const Duration(milliseconds: 600), settle);
  }

  /// Ends a row of zooms from the keyboard.
  Timer? _rest;

  /// After looking around by hand. Without any move yet, this becomes the view: one step for undo,
  /// unless there is [more] to come.
  void lookEnded({bool more = false}) {
    final (m, s) = (model, status.value);
    if (m == null || s.recording) return;
    if (changingMoment && (snapBack.value || s.playing)) {
      stopLooking();
      return;
    }
    if (m.takes.every((t) => !t.enabled) && m.keys.isEmpty) {
      final now = engine.status();
      edit({
        // Once around is the same place, and a still view has no way there to remember.
        'view': {'yaw': now.yaw, 'pitch': (now.pitch + 180) % 360 - 180, 'fov': now.fov},
      }, label: 'view');
      run('look', {'cam': null});
      if (!more) settle();
    }
  }

  /// For changes that live only in the app, like the selected take.
  void refreshScreens() => notifyListeners();

  void stopLooking() => run('look', {'cam': null});

  void decide(int photo, bool? keep) => edit({
    'decisions': {'$photo': keep},
  });

  bool used(int i) {
    final f = frames;
    return f == null || i >= f.used.length || f.used[i];
  }

  /// Helpers at work now. Each does one thing at a time.
  final helping = <String>{};

  void tool(String name, String doing, [Json args = const {}]) {
    // Another song may be chosen while one is read.
    if (!helping.add(name) && args.isEmpty) return;
    working = doing;
    notifyListeners();
    if (run('tool', {'name': name, ...args}) == null) {
      // Started, or refused with a notice already shown.
      if (notice.value != null) {
        helping.remove(name);
        working = null;
        notifyListeners();
      }
    }
  }

  void startExport(List<Object> presets, String folder) {
    export.value = ExportState(running: true, items: presets.length);
    try {
      engine.call('export', {'presets': presets, 'folder': folder});
    } on EngineError catch (e) {
      export.value = ExportState(failed: [e.message]);
    }
  }

  // --- small pictures ------------------------------------------------------------

  late final thumbs = ThumbStore(() {
    notifyListeners();
  });

  @override
  void dispose() {
    _over = true;
    _sub.cancel();
    _held?.cancel();
    _rest?.cancel();
    _ticker?.dispose();
    thumbs.clear();
    super.dispose();
  }
}

/// Film strip pictures, loaded when first asked for.
class ThumbStore {
  ThumbStore(this.arrived);
  final VoidCallback arrived;
  final _have = <String, ui.Image?>{};
  bool _told = false;

  ui.Image? operator [](String path) {
    if (_have.containsKey(path)) {
      final v = _have.remove(path);
      _have[path] = v;
      return v;
    }
    _have[path] = null;
    _load(path);
    return null;
  }

  Future<void> _load(String path) async {
    try {
      final codec = await ui.instantiateImageCodec(await File(path).readAsBytes());
      final image = (await codec.getNextFrame()).image;
      codec.dispose();
      if (!_have.containsKey(path)) return image.dispose();
      _have[path] = image;
      // About 40 MB.
      while (_have.length > 300) {
        _have.remove(_have.keys.first)?.dispose();
      }
    } on Exception {
      // Not written yet, or damaged. Asked for again later.
      _have.remove(path);
      return;
    }
    if (_told) return;
    _told = true;
    scheduleMicrotask(() {
      _told = false;
      arrived();
    });
  }

  void clear() {
    for (final i in _have.values) {
      i?.dispose();
    }
    _have.clear();
  }
}
