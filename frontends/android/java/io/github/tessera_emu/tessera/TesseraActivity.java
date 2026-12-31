// The app's activity: Android's NativeActivity, which runs the Rust library,
// plus what has to happen on the UI thread or through Android's Java APIs.
package io.github.tessera_emu.tessera;

import android.app.NativeActivity;
import android.content.ActivityNotFoundException;
import android.content.Context;
import android.content.Intent;
import android.content.UriPermission;
import android.database.Cursor;
import android.media.AudioAttributes;
import android.net.Uri;
import android.os.Build;
import android.os.Environment;
import android.os.ParcelFileDescriptor;
import android.os.VibrationEffect;
import android.os.Vibrator;
import android.os.VibratorManager;
import android.provider.DocumentsContract;
import android.provider.DocumentsContract.Document;
import android.provider.Settings;
import android.util.Log;
import android.view.InputDevice;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.view.WindowInsetsController;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

public class TesseraActivity extends NativeActivity {
    private static final String TAG = "tessera";
    private static final int PICK_FOLDER = 1;
    private static final int PICK_SAVE_FOLDER = 2;
    private static final int PICK_BIOS_FOLDER = 3;
    /** The preference that lists the folders picked for firmware, as their
     *  tree URIs. */
    private static final String BIOS_FOLDERS = "bios_folders";

    /** Bumped whenever the game folders may have changed: a folder was
     *  picked, or the app came back to the screen (files may have been
     *  copied meanwhile). Read from Rust's threads. */
    private volatile int foldersVersion;

    /** Bumped when a BIOS folder is picked or removed: they're looked
     *  through then, and when the app starts. */
    private volatile int biosVersion;

    /** The folder picked with pickSaveFolder, as "tree uri\tdocument id",
     *  until Rust takes it with takeSaveFolder. */
    private volatile String savePicked;

    @Override
    protected void onCreate(android.os.Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        holdKeyFocus();
    }

    @Override
    protected void onPause() {
        super.onPause();
        // The game stops while the app is away, and so does its rumble.
        rumble(0, 0);
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) {
            holdKeyFocus();
        }
        // Dialogs, the notification shade and a swipe from the edge bring the
        // bars back; hide them again whenever the game window has focus.
        if (hasFocus) {
            hideSystemBars();
        }
    }

    /** Keep a view focused while nothing else is. In touch mode (always at
     *  launch, and after a touch) Android spends the first arrow or button
     *  press on moving focus to a view that can take it, which here is
     *  Slint's text-input view, and the app never sees that press. It
     *  doesn't when a plain view already has focus, so NativeActivity's own
     *  view takes it. Slint's text input still takes focus for the keyboard. */
    private void holdKeyFocus() {
        if (getCurrentFocus() != null) {
            return;
        }
        View content = findViewById(android.R.id.content);
        if (content instanceof ViewGroup && ((ViewGroup) content).getChildCount() > 0) {
            View view = ((ViewGroup) content).getChildAt(0);
            view.setFocusable(true);
            view.setFocusableInTouchMode(true);
            view.requestFocus();
        }
    }

    /** Back on screen after being away (not the first start). */
    @Override
    protected void onRestart() {
        super.onRestart();
        foldersVersion++;
    }

    /** Immersive full screen: no status or navigation bar. A swipe from the
     *  edge shows them for a moment. */
    @SuppressWarnings("deprecation") // the pre-Android 11 flags
    private void hideSystemBars() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            WindowInsetsController c = getWindow().getInsetsController();
            if (c != null) {
                c.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
                c.hide(WindowInsets.Type.systemBars());
            }
        } else {
            getWindow().getDecorView().setSystemUiVisibility(
                    View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                            | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                            | View.SYSTEM_UI_FLAG_FULLSCREEN
                            | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                            | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                            | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN);
        }
    }

    // --- Game folders (Storage Access Framework), called from Rust ---------
    //
    // The user picks each folder once in the system's picker; the read grant
    // is kept across restarts (a persisted URI permission), and the list of
    // grants is the list of folders. No storage permission is needed.

    /** Show the system's folder picker. The answer arrives in
     *  onActivityResult. */
    public void pickFolder() {
        pickTree(PICK_FOLDER);
    }

    /** Show the system's folder picker for a folder of firmware: listFiles
     *  gives what's in it as firmware, whatever it's called. */
    public void pickBiosFolder() {
        pickTree(PICK_BIOS_FOLDER);
    }

    private void pickTree(int request) {
        runOnUiThread(() -> {
            Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
            intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION
                    | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION);
            Uri start = request == PICK_BIOS_FOLDER ? biosBesideGames() : null;
            if (start != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                intent.putExtra(DocumentsContract.EXTRA_INITIAL_URI, start);
            }
            try {
                startActivityForResult(intent, request);
            } catch (ActivityNotFoundException e) {
                Log.w(TAG, "no folder picker: " + e);
            }
        });
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == PICK_SAVE_FOLDER) {
            Uri tree = data == null ? null : data.getData();
            if (resultCode == RESULT_OK && tree != null) {
                Log.i(TAG, "saves folder picked: " + tree);
                savePicked = tree + "\t" + DocumentsContract.getTreeDocumentId(tree);
            }
            return;
        }
        if (requestCode != PICK_FOLDER && requestCode != PICK_BIOS_FOLDER) {
            return;
        }
        Uri tree = data == null ? null : data.getData();
        if (resultCode != RESULT_OK || tree == null) {
            Log.i(TAG, "no folder picked");
            return;
        }
        try {
            getContentResolver().takePersistableUriPermission(tree, Intent.FLAG_GRANT_READ_URI_PERMISSION);
            // Picked again for the other use, it changes over.
            setBiosFolder(tree, requestCode == PICK_BIOS_FOLDER);
            Log.i(TAG, (requestCode == PICK_BIOS_FOLDER ? "BIOS" : "game") + " folder added: " + tree);
        } catch (SecurityException e) {
            Log.w(TAG, "cannot keep access to " + tree + ": " + e);
        }
        foldersVersion++;
    }

    /**
     * Connected controllers, one per line: device id, a tab, the name. Built-in
     * controls (a handheld's) count too; virtual devices don't.
     */
    public String gamepads() {
        StringBuilder out = new StringBuilder();
        for (int id : InputDevice.getDeviceIds()) {
            InputDevice d = InputDevice.getDevice(id);
            if (d == null || d.isVirtual()) {
                continue;
            }
            int s = d.getSources();
            if ((s & InputDevice.SOURCE_GAMEPAD) == InputDevice.SOURCE_GAMEPAD
                    || (s & InputDevice.SOURCE_JOYSTICK) == InputDevice.SOURCE_JOYSTICK) {
                out.append(id).append('\t').append(d.getName().replace('\n', ' ')).append('\n');
            }
        }
        return out.toString();
    }

    private static final AudioAttributes GAME =
            new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_GAME).build();

    /** The motors running now, to stop. */
    private List<Vibrator> rumbling = new ArrayList<>();

    /**
     * Run the rumble motors at an amplitude from 1 to 255 for ms milliseconds,
     * or stop them (0). Rust calls again before the time runs out while the
     * game rumbles, so the motors stop soon after the app does. The motors are
     * the controllers' own, or, when none has one, the device's: a handheld's
     * built-in controls usually have none of their own, and a phone's
     * on-screen gamepad has the phone's.
     */
    public synchronized void rumble(int amplitude, int ms) {
        List<Vibrator> motors = amplitude > 0 ? motors() : new ArrayList<>();
        for (Vibrator v : rumbling) {
            if (!motors.contains(v)) {
                v.cancel();
            }
        }
        for (Vibrator v : motors) {
            int a = v.hasAmplitudeControl() ? amplitude : VibrationEffect.DEFAULT_AMPLITUDE;
            v.vibrate(VibrationEffect.createOneShot(ms, a), GAME);
        }
        rumbling = motors;
    }

    private List<Vibrator> motors() {
        List<Vibrator> out = new ArrayList<>();
        for (int id : InputDevice.getDeviceIds()) {
            InputDevice d = InputDevice.getDevice(id);
            if (d == null || d.isVirtual()) {
                continue;
            }
            int s = d.getSources();
            if ((s & InputDevice.SOURCE_GAMEPAD) == InputDevice.SOURCE_GAMEPAD
                    || (s & InputDevice.SOURCE_JOYSTICK) == InputDevice.SOURCE_JOYSTICK) {
                Vibrator v = d.getVibrator();
                if (v.hasVibrator()) {
                    out.add(v);
                }
            }
        }
        if (out.isEmpty()) {
            Vibrator v;
            if (Build.VERSION.SDK_INT >= 31) {
                VibratorManager m = (VibratorManager) getSystemService(Context.VIBRATOR_MANAGER_SERVICE);
                v = m == null ? null : m.getDefaultVibrator();
            } else {
                v = (Vibrator) getSystemService(Context.VIBRATOR_SERVICE);
            }
            if (v != null && v.hasVibrator()) {
                out.add(v);
            }
        }
        return out;
    }

    /** Where the picker for a BIOS folder starts: a BIOS folder beside the
     *  first game folder (a card with ROMs often has one), if the game
     *  folder isn't a volume's root. The picker starts where it likes if
     *  there's no such folder. */
    private Uri biosBesideGames() {
        Set<String> picked = biosFolders();
        for (UriPermission p : getContentResolver().getPersistedUriPermissions()) {
            Uri tree = p.getUri();
            if (!p.isReadPermission() || !DocumentsContract.isTreeUri(tree) || isBiosFolder(tree, picked)) {
                continue;
            }
            String id = DocumentsContract.getTreeDocumentId(tree);
            int colon = id.indexOf(':');
            if (colon < 0 || colon == id.length() - 1) {
                continue;
            }
            int slash = id.lastIndexOf('/');
            String parent = slash < 0 ? id.substring(0, colon + 1) : id.substring(0, slash + 1);
            return DocumentsContract.buildDocumentUri(tree.getAuthority(), parent + "BIOS");
        }
        return null;
    }

    /** The tree URIs of the folders picked for firmware. */
    private Set<String> biosFolders() {
        return new HashSet<>(getPreferences(MODE_PRIVATE).getStringSet(BIOS_FOLDERS, new HashSet<>()));
    }

    private void setBiosFolder(Uri tree, boolean bios) {
        Set<String> set = biosFolders();
        if (bios ? set.add(tree.toString()) : set.remove(tree.toString())) {
            getPreferences(MODE_PRIVATE).edit().putStringSet(BIOS_FOLDERS, set).apply();
        }
        biosVersion++;
    }

    /** Whether a picked folder holds firmware: it was picked for that, or
     *  it's called BIOS (a handheld's card has one beside ROMs). */
    private boolean isBiosFolder(Uri tree, Set<String> picked) {
        return picked.contains(tree.toString())
                || folderKey(displayName(tree, DocumentsContract.getTreeDocumentId(tree))).equals("bios");
    }

    /** A character for each folder, in folderNames' order: B for one that
     *  holds firmware, G for one with games. */
    public String folderKinds() {
        StringBuilder out = new StringBuilder();
        Set<String> picked = biosFolders();
        for (UriPermission p : getContentResolver().getPersistedUriPermissions()) {
            if (p.isReadPermission() && DocumentsContract.isTreeUri(p.getUri())) {
                out.append(isBiosFolder(p.getUri(), picked) ? 'B' : 'G');
            }
        }
        return out.toString();
    }

    public int biosVersion() {
        return biosVersion;
    }

    /** The files in the BIOS folders and `depth` levels below, as listFiles
     *  gives them, each in the folder `bios`. */
    public String listFirmware(int depth) {
        StringBuilder out = new StringBuilder();
        Set<String> seen = new HashSet<>();
        Set<String> picked = biosFolders();
        for (UriPermission p : getContentResolver().getPersistedUriPermissions()) {
            Uri tree = p.getUri();
            if (p.isReadPermission() && DocumentsContract.isTreeUri(tree) && isBiosFolder(tree, picked)) {
                walk(tree, DocumentsContract.getTreeDocumentId(tree), "bios", depth, depth, seen,
                        new HashSet<>(), new HashSet<>(), out);
            }
        }
        return out.toString();
    }

    public int foldersVersion() {
        return foldersVersion;
    }

    public int folderCount() {
        int n = 0;
        for (UriPermission p : getContentResolver().getPersistedUriPermissions()) {
            if (p.isReadPermission() && DocumentsContract.isTreeUri(p.getUri())) {
                n++;
            }
        }
        return n;
    }

    /** The game folders, one per line, as their tree document ids
     *  ("primary:ROMs/gb", or a volume id like "1234-ABCD:Games"). */
    public String folderNames() {
        StringBuilder out = new StringBuilder();
        for (UriPermission p : getContentResolver().getPersistedUriPermissions()) {
            if (p.isReadPermission() && DocumentsContract.isTreeUri(p.getUri())) {
                out.append(DocumentsContract.getTreeDocumentId(p.getUri())).append('\n');
            }
        }
        return out.toString();
    }

    /** Stop using game folder `index` (in folderNames' order): the app gives
     *  up its access to it. */
    public void removeFolder(int index) {
        int n = 0;
        for (UriPermission p : getContentResolver().getPersistedUriPermissions()) {
            if (p.isReadPermission() && DocumentsContract.isTreeUri(p.getUri())) {
                if (n++ == index) {
                    getContentResolver().releasePersistableUriPermission(p.getUri(), Intent.FLAG_GRANT_READ_URI_PERMISSION);
                    setBiosFolder(p.getUri(), false);
                    Log.i(TAG, "folder removed: " + p.getUri());
                    foldersVersion++;
                    return;
                }
            }
        }
    }

    /** Every file in the game folders and in folders below them, down to
     *  `depth` levels, and as many again below a system's folder: one
     *  "name\tfolder\turi\tsize\tmodified\n" line each, where modified is in
     *  milliseconds since 1970 (0 if the provider doesn't say; so is an
     *  unknown size). `folder` is the system's folder or `bios` folder it's
     *  in, however deep, or else the folder it's directly in (empty for a
     *  game folder itself), as Rust's `FoundFile::folder` has it. A
     *  file reached through two picked folders (one inside the other) is
     *  listed once. Folders whose name, as `folderKey` has it, is one of
     *  `skip` (newline-separated) hold another system's games: not listed.
     *  Those in `systems` are the folders of the systems Tessera plays. A
     *  folder picked that holds firmware is left to listFirmware. */
    public String listFiles(int depth, String skip, String systems) {
        StringBuilder out = new StringBuilder();
        Set<String> seen = new HashSet<>();
        Set<String> skipped = new HashSet<>(Arrays.asList(skip.split("\n")));
        Set<String> named = new HashSet<>(Arrays.asList(systems.split("\n")));
        Set<String> picked = biosFolders();
        for (UriPermission p : getContentResolver().getPersistedUriPermissions()) {
            Uri tree = p.getUri();
            if (p.isReadPermission() && DocumentsContract.isTreeUri(tree)) {
                String root = DocumentsContract.getTreeDocumentId(tree);
                // A BIOS folder's files are listFirmware's.
                if (isBiosFolder(tree, picked)) {
                    continue;
                }
                walk(tree, root, "", depth, depth, seen, skipped, named, out);
            }
        }
        return out.toString();
    }

    /** A document's name, or "" if it can't be had. */
    private String displayName(Uri tree, String id) {
        Uri doc = DocumentsContract.buildDocumentUriUsingTree(tree, id);
        try (Cursor c = getContentResolver().query(doc, new String[] {Document.COLUMN_DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst() && !c.isNull(0)) {
                return c.getString(0);
            }
        } catch (Exception e) {
            Log.w(TAG, "cannot name " + doc + ": " + e);
        }
        return "";
    }

    /** List `dir`, in `folder` as listFiles has it, and `depth` more levels
     *  below; below a system's folder, `fresh` levels. */
    private void walk(Uri tree, String dir, String folder, int depth, int fresh, Set<String> seen,
            Set<String> skipped, Set<String> named, StringBuilder out) {
        boolean firmware = folderKey(folder).equals("bios");
        boolean inSystem = named.contains(folderKey(folder));
        Uri children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, dir);
        String[] columns = {
            Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE,
            Document.COLUMN_SIZE, Document.COLUMN_LAST_MODIFIED,
        };
        try (Cursor c = getContentResolver().query(children, columns, null, null, null)) {
            if (c == null) {
                return;
            }
            while (c.moveToNext()) {
                String id = c.getString(0);
                String name = c.getString(1);
                String mime = c.getString(2);
                if (id == null || name == null || name.startsWith(".")
                        || name.indexOf('\t') >= 0 || name.indexOf('\n') >= 0
                        || !seen.add(tree.getAuthority() + "/" + id)) {
                    continue;
                }
                if (Document.MIME_TYPE_DIR.equals(mime)) {
                    String key = folderKey(name);
                    if (depth <= 0 || skipped.contains(key)) {
                        continue;
                    }
                    boolean system = !firmware && named.contains(key);
                    String inside = firmware || (inSystem && !system) ? folder : name;
                    int below = system && !inSystem ? fresh : depth - 1;
                    walk(tree, id, inside, below, fresh, seen, skipped, named, out);
                } else {
                    out.append(name).append('\t').append(folder).append('\t')
                            .append(DocumentsContract.buildDocumentUriUsingTree(tree, id))
                            .append('\t').append(c.isNull(3) ? 0 : c.getLong(3))
                            .append('\t').append(c.isNull(4) ? 0 : c.getLong(4)).append('\n');
                }
            }
        } catch (Exception e) {
            // A folder that's gone (SD card out) or whose grant was revoked.
            Log.w(TAG, "cannot list " + children + ": " + e);
        }
    }

    /** A folder name as the library compares them: letters and digits,
     *  lower case (`Sega 32X` is `sega32x`), as Rust's `folder_key`. */
    private static String folderKey(String name) {
        StringBuilder key = new StringBuilder();
        for (char c : name.toCharArray()) {
            if ((c >= 'a' && c <= 'z') || (c >= '0' && c <= '9')) {
                key.append(c);
            } else if (c >= 'A' && c <= 'Z') {
                key.append((char) (c - 'A' + 'a'));
            }
        }
        return key.toString();
    }

    /** A file descriptor for reading the document at `uri`, which the caller
     *  owns and closes; -1 if it can't be opened. */
    public int openFile(String uri) {
        try (ParcelFileDescriptor pfd = getContentResolver().openFileDescriptor(Uri.parse(uri), "r")) {
            return pfd == null ? -1 : pfd.detachFd();
        } catch (Exception e) {
            Log.w(TAG, "cannot open " + uri + ": " + e);
            return -1;
        }
    }

    // --- Files beside the game folders -------------------------------------
    //
    // Saves can be kept in a Tessera folder beside ROMs, at a card's root,
    // which the folder picker can't give access to. Only asked for when the
    // player chooses that; everything else works without it.

    /** Whether files outside the app's storage can be written: 2 yes, 1 once
     *  the user allows it (askStorageAccess), 0 not on this Android. */
    public int storageAccess() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) {
            return 0;
        }
        return Environment.isExternalStorageManager() ? 2 : 1;
    }

    /** The internal storage and the cards, as paths, one per line; the cards
     *  first. */
    public String volumes() {
        StringBuilder out = new StringBuilder();
        java.io.File[] own = getExternalFilesDirs(null);
        for (int i = own.length - 1; i >= 0; i--) {
            // /storage/1234-ABCD/Android/data/<package>/files; null for a
            // card that's on its way out.
            int at = own[i] == null ? -1 : own[i].getPath().indexOf("/Android/");
            if (at > 0) {
                out.append(own[i].getPath(), 0, at).append('\n');
            }
        }
        return out.toString();
    }

    /** Show the system's "All files access" screen for Tessera. */
    public void askStorageAccess() {
        runOnUiThread(() -> {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) {
                return;
            }
            try {
                startActivity(new Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                        Uri.fromParts("package", getPackageName(), null)));
            } catch (ActivityNotFoundException e) {
                // Some devices only have the list of every app.
                try {
                    startActivity(new Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION));
                } catch (ActivityNotFoundException e2) {
                    Log.w(TAG, "no screen for all files access: " + e2);
                }
            }
        });
    }

    // --- Another emulator's saves folder, for importing and exporting ------
    //
    // Picked for one import or export, with write access, and not kept: it
    // isn't a game folder. The grant lasts while the app runs.

    /** Show the system's folder picker for a saves folder, starting at
     *  RetroArch's. The answer is kept for takeSaveFolder. */
    public void pickSaveFolder(boolean retroarch) {
        runOnUiThread(() -> {
            Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
            intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION
                    | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
            if (retroarch && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                intent.putExtra(DocumentsContract.EXTRA_INITIAL_URI, DocumentsContract.buildDocumentUri(
                        "com.android.externalstorage.documents", "primary:RetroArch/saves"));
            }
            try {
                startActivityForResult(intent, PICK_SAVE_FOLDER);
            } catch (ActivityNotFoundException e) {
                Log.w(TAG, "no folder picker: " + e);
            }
        });
    }

    /** The saves folder picked since the last call, as "tree uri\tdocument
     *  id"; empty if none. */
    public String takeSaveFolder() {
        String picked = savePicked;
        savePicked = null;
        return picked == null ? "" : picked;
    }

    /** The files in a saves folder and in the folders directly in it, as
     *  listFiles gives them. */
    public String listSaveFolder(String tree) {
        StringBuilder out = new StringBuilder();
        Uri uri = Uri.parse(tree);
        walk(uri, DocumentsContract.getTreeDocumentId(uri), "", 1, 1, new HashSet<>(), new HashSet<>(), new HashSet<>(), out);
        return out.toString();
    }

    /** A file descriptor for writing `name` directly in the saves folder
     *  `tree`, made empty first (made, if there's no file of that name),
     *  which the caller owns and closes; -1 if it can't be. */
    public int createFile(String tree, String name) {
        try {
            Uri uri = Uri.parse(tree);
            String dir = DocumentsContract.getTreeDocumentId(uri);
            Uri doc = null;
            String[] columns = {Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME};
            try (Cursor c = getContentResolver().query(
                    DocumentsContract.buildChildDocumentsUriUsingTree(uri, dir), columns, null, null, null)) {
                while (c != null && c.moveToNext()) {
                    if (name.equals(c.getString(1))) {
                        doc = DocumentsContract.buildDocumentUriUsingTree(uri, c.getString(0));
                        break;
                    }
                }
            }
            if (doc == null) {
                doc = DocumentsContract.createDocument(getContentResolver(),
                        DocumentsContract.buildDocumentUriUsingTree(uri, dir), "application/octet-stream", name);
            }
            if (doc == null) {
                return -1;
            }
            try (ParcelFileDescriptor pfd = getContentResolver().openFileDescriptor(doc, "wt")) {
                return pfd == null ? -1 : pfd.detachFd();
            }
        } catch (Exception e) {
            Log.w(TAG, "cannot write " + name + " in " + tree + ": " + e);
            return -1;
        }
    }
}
