/// The link to the Rust engine: small C functions, with JSON for commands.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:ffi';
import 'dart:io';
import 'dart:isolate';

import 'package:ffi/ffi.dart';
import 'package:flutter/services.dart';

typedef Json = Map<String, dynamic>;

/// What the preview is doing right now. Read at every screen refresh.
class Status {
  const Status({this.t = 0, this.duration = 0, this.photo = 0, this.rate = 1, this.yaw = 0, this.pitch = 0, this.roll = 0, this.fov = 80, this.flags = 0, this.drawn = 0});
  final double t, duration, photo, rate, yaw, pitch, roll, fov;
  final int flags, drawn;

  bool get playing => flags & 1 != 0;
  bool get recording => flags & 2 != 0;
  bool get looking => flags & 4 != 0;
  bool get sharp => flags & 8 != 0;

  /// Playing begins as soon as the song is ready.
  bool get waiting => flags & 16 != 0;

  bool same(Status o) =>
      t == o.t && duration == o.duration && photo == o.photo && rate == o.rate && yaw == o.yaw && pitch == o.pitch && roll == o.roll && fov == o.fov && flags == o.flags;
}

class EngineError implements Exception {
  EngineError(this.message);
  final String message;
  @override
  String toString() => message;
}

abstract class Engine {
  Stream<Json> get events;

  /// Runs a command and returns its answer. Throws [EngineError].
  dynamic call(String op, [Json args = const {}]);

  /// The same for commands that take a while.
  Future<dynamic> callSlow(String op, [Json args = const {}]);

  void tick();
  void look(double yaw, double pitch, double roll, double fov);

  /// What a game controller does now, where the window hears it instead of the engine.
  void pad(String? name, List<double> axes, int held) {}
  Status status();

  /// The Flutter texture with the live picture, if there is one.
  Future<int?> texture();

  /// Makes room for pictures of this size, before the engine is asked for them.
  Future<void> room(int w, int h) async {}
  void stop();
}

final class _Status extends Struct {
  @Double()
  external double t;
  @Double()
  external double duration;
  @Float()
  external double photo;
  @Float()
  external double rate;
  @Float()
  external double yaw;
  @Float()
  external double pitch;
  @Float()
  external double roll;
  @Float()
  external double fov;
  @Uint32()
  external int flags;
  @Uint32()
  external int drawn;
}

typedef _EventC = Void Function(Pointer<Utf8>);

/// Runs as an installed Windows package, as the Microsoft Store version does.
bool fromStore() {
  if (!Platform.isWindows) return false;
  final name = DynamicLibrary.open('kernel32.dll').lookupFunction<Int32 Function(Pointer<Uint32>, Pointer<Uint16>), int Function(Pointer<Uint32>, Pointer<Uint16>)>('GetCurrentPackageFullName');
  final length = calloc<Uint32>();
  try {
    // 15700: this program has no package.
    return name(length, nullptr) != 15700;
  } finally {
    calloc.free(length);
  }
}

DynamicLibrary _open() => DynamicLibrary.open(
  Platform.isWindows
      ? 'otl.dll'
      : Platform.isMacOS
      ? '@rpath/libotl.dylib'
      : 'libotl.so',
);

class _Calls {
  _Calls(DynamicLibrary lib)
    : _call = lib.lookupFunction<Pointer<Utf8> Function(Pointer<Utf8>), Pointer<Utf8> Function(Pointer<Utf8>)>('otl_call'),
      _free = lib.lookupFunction<Void Function(Pointer<Utf8>), void Function(Pointer<Utf8>)>('otl_free');
  final Pointer<Utf8> Function(Pointer<Utf8>) _call;
  final void Function(Pointer<Utf8>) _free;

  String take(Pointer<Utf8> p) {
    final s = p.toDartString();
    _free(p);
    return s;
  }

  String run(String cmd) {
    final c = cmd.toNativeUtf8();
    try {
      return take(_call(c));
    } finally {
      malloc.free(c);
    }
  }
}

dynamic _answer(String s) {
  final r = jsonDecode(s) as Json;
  if (r['error'] != null) throw EngineError(r['error'] as String);
  return r['ok'];
}

class NativeEngine extends Engine {
  NativeEngine._(this._lib, this._calls)
    : _tick = _lib.lookupFunction<Void Function(), void Function()>('otl_tick', isLeaf: true),
      _look = _lib.lookupFunction<Void Function(Float, Float, Float, Float), void Function(double, double, double, double)>('otl_look', isLeaf: true),
      _read = _lib.lookupFunction<Void Function(Pointer<_Status>), void Function(Pointer<_Status>)>('otl_status', isLeaf: true);

  final DynamicLibrary _lib;
  final _Calls _calls;
  final void Function() _tick;
  final void Function(double, double, double, double) _look;
  final void Function(Pointer<_Status>) _read;
  final _status = calloc<_Status>();
  final _events = StreamController<Json>.broadcast();
  NativeCallable<_EventC>? _listen;

  /// [photoWidth] and [room] size the store of preview photos on the graphics card.
  static NativeEngine start(String root, {int photoWidth = 2560, int room = 64}) {
    final lib = _open();
    final e = NativeEngine._(lib, _Calls(lib));
    final listen = NativeCallable<_EventC>.listener((Pointer<Utf8> p) {
      final s = e._calls.take(p);
      if (!e._events.isClosed) e._events.add(jsonDecode(s) as Json);
    });
    e._listen = listen;
    final begin = lib
        .lookupFunction<
          Pointer<Utf8> Function(Pointer<Utf8>, Uint32, Uint32, Pointer<NativeFunction<_EventC>>),
          Pointer<Utf8> Function(Pointer<Utf8>, int, int, Pointer<NativeFunction<_EventC>>)
        >('otl_start');
    final r = root.toNativeUtf8();
    final bad = begin(r, photoWidth, room, listen.nativeFunction);
    malloc.free(r);
    if (bad != nullptr) throw EngineError(e._calls.take(bad));
    return e;
  }

  @override
  Stream<Json> get events => _events.stream;

  @override
  dynamic call(String op, [Json args = const {}]) => _answer(_calls.run(jsonEncode({'op': op, ...args})));

  @override
  Future<dynamic> callSlow(String op, [Json args = const {}]) async {
    final cmd = jsonEncode({'op': op, ...args});
    return _answer(await Isolate.run(() => _Calls(_open()).run(cmd)));
  }

  @override
  void tick() => _tick();

  @override
  void look(double yaw, double pitch, double roll, double fov) => _look(yaw, pitch, roll, fov);

  @override
  void pad(String? name, List<double> axes, int held) {
    final f = _lib.lookupFunction<Void Function(Pointer<Utf8>, Pointer<Float>, Uint32), void Function(Pointer<Utf8>, Pointer<Float>, int)>('otl_pad');
    final n = name?.toNativeUtf8() ?? nullptr;
    final a = calloc<Float>(6);
    for (var i = 0; i < 6 && i < axes.length; i++) {
      a[i] = axes[i];
    }
    f(n, a, held);
    calloc.free(a);
    if (name != null) malloc.free(n);
  }

  @override
  Status status() {
    _read(_status);
    final s = _status.ref;
    return Status(t: s.t, duration: s.duration, photo: s.photo, rate: s.rate, yaw: s.yaw, pitch: s.pitch, roll: s.roll, fov: s.fov, flags: s.flags, drawn: s.drawn);
  }

  @override
  Future<void> room(int w, int h) async {
    if (Platform.isAndroid) await const MethodChannel('opentimelapser/preview').invokeMethod<void>('size', [w, h]);
  }

  @override
  Future<int?> texture() => const MethodChannel('opentimelapser/preview').invokeMethod<int>('texture');

  @override
  void stop() {
    _lib.lookupFunction<Void Function(), void Function()>('otl_stop')();
    _listen?.close();
    _events.close();
  }
}
