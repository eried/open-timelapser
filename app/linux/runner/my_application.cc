#include "my_application.h"

#include <flutter_linux/flutter_linux.h>

#include "drop_target.h"
#include "flutter/generated_plugin_registrant.h"
#include "preview_texture.h"

// The window's size. When it is |whole| it fills its screen, and this is the
// size it goes back to.
struct Size {
  int w, h;
  gboolean whole;
};

struct _MyApplication {
  GtkApplication parent_instance;
  char** dart_entrypoint_arguments;
  Size size;
};

G_DEFINE_TYPE(MyApplication, my_application, GTK_TYPE_APPLICATION)

// A window that does not fit in |w| x |h| fills the screen.
static constexpr Size fit(Size s, int w, int h) {
  return s.w <= w && s.h <= h
             ? s
             : Size{MIN(s.w, w * 9 / 10), MIN(s.h, h * 9 / 10), TRUE};
}
// Tried whenever this is built.
static_assert(!fit({1480, 940, FALSE}, 1920, 1053).whole, "it fits");
static_assert(fit({1480, 940, FALSE}, 1536, 837).whole &&
                  fit({1480, 940, FALSE}, 1536, 837).h == 753,
              "too high at 125%");
static_assert(fit({800, 600, TRUE}, 1920, 1053).whole, "it filled the screen");

// Beside the app's other settings.
static char* size_file() {
  const char* library = g_getenv("OTL_LIBRARY");
  return library && *library
             ? g_build_filename(library, "window.ini", nullptr)
             : g_build_filename(g_get_user_data_dir(), "OpenTimelapser",
                                "window.ini", nullptr);
}

// The size the window had when it was last closed, or else a good one.
static Size read_size() {
  Size size = {1480, 940, FALSE};
  g_autofree char* path = size_file();
  g_autoptr(GKeyFile) file = g_key_file_new();
  g_key_file_load_from_file(file, path, G_KEY_FILE_NONE, nullptr);
  const int w = g_key_file_get_integer(file, "window", "width", nullptr);
  const int h = g_key_file_get_integer(file, "window", "height", nullptr);
  const bool left = w > 0 && h > 0;
  if (left) {
    size = {w, h, g_key_file_get_boolean(file, "window", "whole", nullptr)};
  }

  // It may have been left on the largest screen. New ones open on the main one.
  GdkDisplay* display = gdk_display_get_default();
  GdkRectangle room = {};
  for (int i = 0; i < gdk_display_get_n_monitors(display); i++) {
    GdkMonitor* monitor = gdk_display_get_monitor(display, i);
    GdkRectangle r;
    gdk_monitor_get_workarea(monitor, &r);
    if (i == 0 || (left ? r.width * r.height > room.width * room.height
                        : gdk_monitor_is_primary(monitor))) {
      room = r;
    }
  }
  return room.width > 0 ? fit(size, room.width, room.height) : size;
}

static void keep_size(Size size) {
  g_autofree char* path = size_file();
  g_autofree char* folder = g_path_get_dirname(path);
  g_mkdir_with_parents(folder, 0755);
  g_autoptr(GKeyFile) file = g_key_file_new();
  g_key_file_set_integer(file, "window", "width", size.w);
  g_key_file_set_integer(file, "window", "height", size.h);
  g_key_file_set_boolean(file, "window", "whole", size.whole);
  g_key_file_save_to_file(file, path, nullptr);
}

static gboolean state_cb(GtkWidget* window, GdkEventWindowState* event,
                         MyApplication* self) {
  self->size.whole =
      (event->new_window_state &
       (GDK_WINDOW_STATE_MAXIMIZED | GDK_WINDOW_STATE_FULLSCREEN)) != 0;
  return FALSE;
}

static void size_cb(GtkWidget* window, GdkRectangle* at, MyApplication* self) {
  if (!self->size.whole) {
    gtk_window_get_size(GTK_WINDOW(window), &self->size.w, &self->size.h);
  }
}

// Called when first Flutter frame received.
static void first_frame_cb(MyApplication* self, FlView* view) {
  gtk_widget_show(gtk_widget_get_toplevel(GTK_WIDGET(view)));
}

// Implements GApplication::activate.
static void my_application_activate(GApplication* application) {
  MyApplication* self = MY_APPLICATION(application);

  GtkWindow* window =
      GTK_WINDOW(gtk_application_window_new(GTK_APPLICATION(application)));
  self->size = read_size();
  gtk_window_set_default_size(window, self->size.w, self->size.h);
  if (self->size.whole) {
    gtk_window_maximize(window);
  }
  g_signal_connect(window, "window-state-event", G_CALLBACK(state_cb), self);
  g_signal_connect(window, "size-allocate", G_CALLBACK(size_cb), self);

  gtk_window_set_title(window, "Open Timelapser");

  g_autoptr(FlDartProject) project = fl_dart_project_new();
  fl_dart_project_set_dart_entrypoint_arguments(
      project, self->dart_entrypoint_arguments);

  FlView* view = fl_view_new(project);
  GdkRGBA background_color;
  // Background defaults to black, override it here if necessary, e.g. #00000000
  // for transparent.
  gdk_rgba_parse(&background_color, "#000000");
  fl_view_set_background_color(view, &background_color);
  gtk_widget_show(GTK_WIDGET(view));
  gtk_container_add(GTK_CONTAINER(window), GTK_WIDGET(view));

  // Show the window when Flutter renders.
  // Requires the view to be realized so we can start rendering.
  g_signal_connect_swapped(view, "first-frame", G_CALLBACK(first_frame_cb),
                           self);
  gtk_widget_realize(GTK_WIDGET(view));

  fl_register_plugins(FL_PLUGIN_REGISTRY(view));
  preview_start(view);
  drop_start(view);

  gtk_widget_grab_focus(GTK_WIDGET(view));
}

// Implements GApplication::local_command_line.
static gboolean my_application_local_command_line(GApplication* application,
                                                  gchar*** arguments,
                                                  int* exit_status) {
  MyApplication* self = MY_APPLICATION(application);
  // Strip out the first argument as it is the binary name.
  self->dart_entrypoint_arguments = g_strdupv(*arguments + 1);

  g_autoptr(GError) error = nullptr;
  if (!g_application_register(application, nullptr, &error)) {
    g_warning("Failed to register: %s", error->message);
    *exit_status = 1;
    return TRUE;
  }

  g_application_activate(application);
  *exit_status = 0;

  return TRUE;
}

// Implements GApplication::startup.
static void my_application_startup(GApplication* application) {
  // MyApplication* self = MY_APPLICATION(object);

  // Perform any actions required at application startup.

  G_APPLICATION_CLASS(my_application_parent_class)->startup(application);
}

// Implements GApplication::shutdown.
static void my_application_shutdown(GApplication* application) {
  MyApplication* self = MY_APPLICATION(application);

  preview_stop();
  if (self->size.w > 0) {
    keep_size(self->size);
  }

  G_APPLICATION_CLASS(my_application_parent_class)->shutdown(application);
}

// Implements GObject::dispose.
static void my_application_dispose(GObject* object) {
  MyApplication* self = MY_APPLICATION(object);
  g_clear_pointer(&self->dart_entrypoint_arguments, g_strfreev);
  G_OBJECT_CLASS(my_application_parent_class)->dispose(object);
}

static void my_application_class_init(MyApplicationClass* klass) {
  G_APPLICATION_CLASS(klass)->activate = my_application_activate;
  G_APPLICATION_CLASS(klass)->local_command_line =
      my_application_local_command_line;
  G_APPLICATION_CLASS(klass)->startup = my_application_startup;
  G_APPLICATION_CLASS(klass)->shutdown = my_application_shutdown;
  G_OBJECT_CLASS(klass)->dispose = my_application_dispose;
}

static void my_application_init(MyApplication* self) {}

MyApplication* my_application_new() {
  // Set the program name to the application ID, which helps various systems
  // like GTK and desktop environments map this running application to its
  // corresponding .desktop file. This ensures better integration by allowing
  // the application to be recognized beyond its binary name.
  g_set_prgname(APPLICATION_ID);

  return MY_APPLICATION(g_object_new(my_application_get_type(),
                                     "application-id", APPLICATION_ID, "flags",
                                     G_APPLICATION_NON_UNIQUE, nullptr));
}
