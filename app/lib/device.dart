/// Folders, files, cards and finished videos, the way each system does them.
library;

import 'dart:async';
import 'dart:ffi';
import 'dart:io';

import 'package:ffi/ffi.dart';
import 'package:file_selector/file_selector.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

/// Phones have no windows, keys or mouse, and their own storage rules.
/// Tests change it.
bool onPhone = Platform.isAndroid || Platform.isIOS;

const _files = MethodChannel('opentimelapser/files');

/// Where the app keeps its things on a phone, and where photos and videos go. Set by [findPlaces].
String phoneRoot = '', phoneMovies = '', phonePictures = '';

/// A drive that holds a camera's photos.
class Drive {
  const Drive(this.name, this.path, {this.changes = false});
  final String name, path;

  /// It stays when its card is taken out, as a card reader does on Windows.
  final bool changes;
}

Future<void> findPlaces() async {
  if (!Platform.isAndroid) return;
  phoneRoot = (await _files.invokeMethod<String>('root'))!;
  phoneMovies = (await _files.invokeMethod<String>('movies'))!;
  phonePictures = (await _files.invokeMethod<String>('pictures'))!;
}

/// A phone copies a file picked in another app, which takes minutes for a long video.
final copying = ValueNotifier(false);

Timer? _looking;
AppLifecycleListener? _coming;

/// Calls [f] when a card may have come or gone. A phone says when. A computer is looked at again
/// every few seconds, and from scratch when the app comes back into sight.
void onDrives(void Function({bool anew})? f) {
  if (Platform.isAndroid) {
    return _files.setMethodCallHandler(f == null ? null : (c) async {
      if (c.method == 'copying') {
        copying.value = true;
      } else {
        f();
      }
    });
  }
  _looking?.cancel();
  _coming?.dispose();
  _looking = f == null
      ? null
      : Timer.periodic(const Duration(seconds: 3), (_) {
          // Nobody looks at a window that is put away.
          if (WidgetsBinding.instance.lifecycleState != AppLifecycleState.hidden) f();
        });
  _coming = f == null ? null : AppLifecycleListener(onResume: () => f(anew: true));
}

/// Whether the app may read photos where they are. Only phones ask.
Future<bool> mayRead() async => !Platform.isAndroid || (await _files.invokeMethod<bool>('access') ?? false);

/// Opens the phone's own switch for it.
Future<void> askToRead() => _files.invokeMethod('ask_access');

/// Where cards show up in these folders, each once.
Future<List<Drive>> _mounted(List<String> places) async => [
  for (final place in places)
    // No such place here, or it went away.
    for (final d in await Directory(place).list().toList().onError<FileSystemException>((_, _) => const []))
      if (d is Directory) Drive('Camera on ${d.path.split('/').last}', '${d.path}/DCIM'),
];

/// The letters Windows has now, one bit each. Asking for them does not touch a disk.
@visibleForTesting
int letters() => DynamicLibrary.open('kernel32.dll').lookupFunction<Uint32 Function(), int Function()>('GetLogicalDrives')();

/// The drives with these letters, but for A to C.
@visibleForTesting
List<Drive> drivesAt(int letters) {
  final kind = DynamicLibrary.open('kernel32.dll').lookupFunction<Uint32 Function(Pointer<Utf16>), int Function(Pointer<Utf16>)>('GetDriveTypeW');
  return using(
    (memory) => [
      for (var i = 3; i < 26; i++)
        if (letters & 1 << i != 0)
          // 2: its card or disk can be taken out.
          if (String.fromCharCode(65 + i) case final c) Drive('Camera on $c:', '$c:/DCIM', changes: kind('$c:\\'.toNativeUtf16(allocator: memory)) == 2),
    ],
  );
}

/// Where a card could be on a computer, and whether a folder is there. Tests answer both themselves.
@visibleForTesting
Future<List<Drive>> Function() placesForCards = () async {
  if (Platform.isWindows) return drivesAt(letters());
  if (Platform.isMacOS) return _mounted(['/Volumes']);
  final user = Platform.environment['USER'] ?? '';
  return _mounted(['/run/media/$user', '/media/$user', '/media']);
};
@visibleForTesting
Future<bool> Function(String folder) folderIsThere = (f) => Directory(f).exists();

/// What drives answered last and how often they were asked, and those that have not answered yet.
final _known = <String, (bool, int)>{};
final _asking = <String, Future<bool>>{};

/// Whether a drive holds photos. One whose server is away can take half a minute to say so, and
/// counts as empty until it does.
Future<bool> _holds(Drive d) async {
  // A new drive may need a moment until its folders are there. After that a sleeping disk is left alone.
  if (_known[d.path] case (final there, final times) when !d.changes && (there || times >= 5)) return there;
  final asking = _asking[d.path] ??= folderIsThere(d.path).onError((_, _) => false).then((there) {
    _asking.remove(d.path);
    _known[d.path] = (there, (_known[d.path]?.$2 ?? 0) + 1);
    return there;
  });
  return asking.timeout(const Duration(seconds: 1), onTimeout: () => false);
}

/// Opens a finished video, or the folder it is in.
Future<void> openVideo(String path) => switch (Platform.operatingSystem) {
  'windows' => Process.run('explorer.exe', [path]),
  'macos' => Process.run('open', [path]),
  _ => Process.run('xdg-open', [path]),
};
Future<void> showVideo(String path) => switch (Platform.operatingSystem) {
  'windows' => Process.run('explorer.exe', selectIn(path)),
  'macos' => Process.run('open', ['-R', path]),
  _ => Process.run('xdg-open', [File(path).parent.path]),
};

/// The folder this system keeps videos in, wherever it was moved and whatever it is called. Null
/// when the system does not say, or it is not there.
String? videosFolder(Map<String, String> env, [String? system]) {
  final at = switch (system ?? Platform.operatingSystem) {
    'windows' => _windowsVideos(),
    'linux' => _linuxVideos(env),
    _ => null,
  };
  return at != null && Directory(at).existsSync() ? at : null;
}

/// Linux names it in the user's language: `XDG_VIDEOS_DIR="$HOME/Vídeos"`.
String? _linuxVideos(Map<String, String> env) {
  final home = env['HOME'];
  if (home == null) return null;
  final config = env['XDG_CONFIG_HOME'] ?? '';
  try {
    final text = File('${config.isEmpty ? '$home/.config' : config}/user-dirs.dirs').readAsStringSync();
    final at = RegExp(r'^\s*XDG_VIDEOS_DIR="(.*)"', multiLine: true).firstMatch(text)?[1]?.replaceFirst(r'$HOME', home);
    // The home folder itself stands for none.
    return at == null || at.replaceFirst(RegExp(r'/+$'), '') == home ? null : at;
  } on FileSystemException {
    return null;
  }
}

String? _windowsVideos() {
  final shell = DynamicLibrary.open('shell32.dll').lookupFunction<Int32 Function(Pointer<Uint8>, Uint32, IntPtr, Pointer<Pointer<Utf16>>), int Function(Pointer<Uint8>, int, int, Pointer<Pointer<Utf16>>)>('SHGetKnownFolderPath');
  final free = DynamicLibrary.open('ole32.dll').lookupFunction<Void Function(Pointer<Utf16>), void Function(Pointer<Utf16>)>('CoTaskMemFree');
  final id = calloc<Uint8>(16), out = calloc<Pointer<Utf16>>();
  try {
    // FOLDERID_Videos, 18989B1D-99B5-455B-841C-AB7C74E4DDFC, as it lies in memory.
    id.asTypedList(16).setAll(0, const [0x1D, 0x9B, 0x98, 0x18, 0xB5, 0x99, 0x5B, 0x45, 0x84, 0x1C, 0xAB, 0x7C, 0x74, 0xE4, 0xDD, 0xFC]);
    final path = shell(id, 0, 0, out) == 0 ? out.value.toDartString() : null;
    free(out.value);
    return path;
  } finally {
    calloc
      ..free(id)
      ..free(out);
  }
}

/// Opens a folder in the system's file manager.
Future<void> openFolder(String path) => openVideo(Platform.isWindows ? path.replaceAll('/', r'\') : path);

/// Opens a page in the browser.
Future<void> openPage(String address) => switch (Platform.operatingSystem) {
  'android' => _files.invokeMethod('web', address),
  'windows' => Process.run('rundll32.exe', ['url.dll,FileProtocolHandler', address]),
  'macos' => Process.run('open', [address]),
  _ => Process.run('xdg-open', [address]),
};

/// What Windows' file manager is told to show a file. In one piece the space in a name would be
/// taken for the end of it, and slashes for options.
List<String> selectIn(String path) => ['/select,', path.replaceAll('/', r'\')];

/// Drives with photos from a camera on them. All are asked at once, also those known well when
/// they are looked at [anew].
Future<List<Drive>> drives({bool anew = false}) async {
  if (!Platform.isAndroid) {
    final all = await placesForCards();
    if (anew) _known.clear();
    _known.removeWhere((path, _) => all.every((d) => d.path != path));
    final there = await Future.wait(all.map(_holds));
    return [for (final (i, d) in all.indexed) if (there[i]) d];
  }
  return [
    for (final d in await _files.invokeListMethod<Map<Object?, Object?>>('cards') ?? const <Map<Object?, Object?>>[])
      if (d case {'name': final String name, 'path': final String path})
        // A drive without the folder cameras use may still hold photos.
        Drive(name, Directory('$path/DCIM').existsSync() ? '$path/DCIM' : path),
  ];
}

Future<String?> pickFolder({String button = 'Open', String? from}) =>
    Platform.isAndroid ? _files.invokeMethod<String>('folder') : getDirectoryPath(confirmButtonText: button, initialDirectory: from);

/// Linux tells `mp4` from `MP4`, and cameras write capitals.
List<String> endingsFor(List<String> endings, {bool? linux}) => linux ?? Platform.isLinux ? [for (final e in endings) ...{e, e.toUpperCase()}] : endings;

/// Asks for one file. Phones know kinds of files, such as `video/*`, rather than endings.
Future<String?> pickFile(String label, List<String> endings, List<String> kinds, {String? button}) async => Platform.isAndroid
    ? _files.invokeMethod<String>('file', kinds).whenComplete(() => copying.value = false)
    : (await openFile(
        acceptedTypeGroups: [XTypeGroup(label: label, extensions: endingsFor(endings))],
        confirmButtonText: button,
      ))?.path;

/// Tells the gallery about a new video, and gives its address there.
Future<String?> madeVideo(String path) => _files.invokeMethod<String>('made', path);
Future<void> playVideo(String address) => _files.invokeMethod('play', address);
Future<void> shareVideo(String address) => _files.invokeMethod('share', address);

/// Says how long work ended where it is seen without the app. Only a phone has such a place.
void tellOutside(String text) {
  if (Platform.isAndroid) _files.invokeMethod<void>('over', text);
}

String? _said;

/// Keeps the phone working with the screen off. Null when there is nothing to do.
/// Its progress is shown in the notifications, which a phone may first [ask] about.
void working(String? what, {double? part, bool ask = false}) {
  if (!Platform.isAndroid) return;
  final now = what == null ? null : '$what ${((part ?? -1) * 100).round()}';
  if (now == _said) return;
  _said = now;
  what == null ? _files.invokeMethod<void>('idle') : _files.invokeMethod<void>('busy', {'text': what, 'part': part, 'ask': ask});
}
