package de.alorbach.pokesight;

import de.alorbach.pokesight.battle.BattleMonitor;
import de.alorbach.pokesight.battle.BattleScanner;
import de.alorbach.pokesight.battle.NameMatcher;
import de.alorbach.pokesight.capture.RobotScreenSource;
import de.alorbach.pokesight.game.GameCatalog;
import de.alorbach.pokesight.game.GameDefinition;
import de.alorbach.pokesight.game.GameRulesets;
import de.alorbach.pokesight.matchup.MatchupCalculator;
import de.alorbach.pokesight.ocr.GlyphFont;
import de.alorbach.pokesight.ocr.TesseractTextRecognizer;
import de.alorbach.pokesight.ocr.TextRecognizer;
import de.alorbach.pokesight.ruleset.Ruleset;
import de.alorbach.pokesight.settings.SettingsStore;
import de.alorbach.pokesight.ui.BattleView;
import de.alorbach.pokesight.ui.SessionSettings;
import de.alorbach.pokesight.ui.StartView;
import de.alorbach.pokesight.ui.Theme;
import de.alorbach.pokesight.ui.WindowState;
import de.alorbach.pokesight.update.UpdateCheck;
import javafx.application.Application;
import javafx.application.Platform;
import javafx.scene.Scene;
import javafx.scene.layout.Pane;
import javafx.stage.Stage;

import java.awt.AWTException;
import java.io.IOException;
import java.nio.file.Path;
import java.time.Duration;
import java.util.List;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CompletionException;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;

/** Entry point: start screen (game, language, screen areas) -> battle view. Wires all components. */
public final class PokeSightApp extends Application {

    private static final Duration SCAN_INTERVAL = Duration.ofMillis(700);
    /** Learned letter shapes are also saved while playing, so a crash or a killed process loses little. */
    private static final Duration GLYPH_SAVE_INTERVAL = Duration.ofMinutes(1);
    private static final System.Logger LOG = System.getLogger(PokeSightApp.class.getName());

    private Stage stage;
    private SettingsStore store;
    private Session session;
    private StartView startView;
    private UpdateCheck.Release newerRelease;

    public static void main(String[] args) {
        launch(args);
    }

    @Override
    public void start(Stage stage) {
        this.stage = stage;
        this.store = SettingsStore.openDefault();
        Scene scene = new Scene(new Pane(), Theme.DEFAULT_WIDTH, Theme.DEFAULT_HEIGHT);
        Theme.apply(scene);
        stage.setTitle("PokeSight");
        Theme.decorate(stage);
        stage.setScene(scene);
        WindowState.restore(stage, store);
        stage.widthProperty().addListener((obs, old, width) -> {
            if (stage.isShowing() && !stage.isMaximized() && !stage.isIconified() && width.doubleValue() < stage.getMinWidth()) {
                Platform.runLater(() -> {
                    if (stage.getWidth() < stage.getMinWidth()) {
                        stage.setWidth(stage.getMinWidth());
                    }
                });
            }
        });
        stage.heightProperty().addListener((obs, old, height) -> {
            if (stage.isShowing() && !stage.isMaximized() && !stage.isIconified() && height.doubleValue() < stage.getMinHeight()) {
                Platform.runLater(() -> {
                    if (stage.getHeight() < stage.getMinHeight()) {
                        stage.setHeight(stage.getMinHeight());
                    }
                });
            }
        });
        showStartView();
        stage.show();
        applyMinSize(Theme.START_MIN_WIDTH, Theme.START_MIN_HEIGHT);
        if (store.app().checksForUpdates()) {
            UpdateCheck.currentVersion().ifPresent(current -> UpdateCheck.newerThan(current)
                    .thenAccept(release -> release.ifPresent(found -> Platform.runLater(() -> {
                        newerRelease = found;
                        showUpdate();
                    }))));
        }
    }

    private void showUpdate() {
        if (newerRelease != null && startView != null && stage.getScene().getRoot() == startView) {
            startView.showUpdate(newerRelease, page -> getHostServices().showDocument(page.toString()));
        }
    }

    private void applyMinSize(double minWidth, double minHeight) {
        stage.setMinWidth(minWidth);
        stage.setMinHeight(minHeight);
        if (stage.isShowing() && !stage.isMaximized() && !stage.isIconified()) {
            if (stage.getWidth() < minWidth) {
                stage.setWidth(minWidth);
            }
            if (stage.getHeight() < minHeight) {
                stage.setHeight(minHeight);
            }
        }
    }

    private void showStartView() {
        closeSession();
        List<GameDefinition> games;
        try {
            games = GameCatalog.load();
        } catch (RuntimeException e) {
            showError("Cannot load the game list", e);
            Platform.exit();
            return;
        }
        startView = new StartView(games, store, this::startSession);
        if (stage.isShowing()) {
            applyMinSize(Theme.START_MIN_WIDTH, Theme.START_MIN_HEIGHT);
        }
        stage.getScene().setRoot(startView);
        showUpdate();
    }

    private void startSession(SessionSettings settings) {
        // Loading the OCR engine takes about as long as building the battle view: both at once.
        CompletableFuture<TextRecognizer> ocr = new CompletableFuture<>();
        Thread.ofVirtual().name("ocr-init").start(() -> {
            try {
                ocr.complete(new TesseractTextRecognizer(settings.language()));
            } catch (IOException | RuntimeException e) {
                ocr.completeExceptionally(e);
            }
        });
        TextRecognizer recognizer = null;
        try {
            Ruleset ruleset = GameRulesets.load(settings.game(), settings.options());
            Path glyphFile = GlyphFont.defaultFile(settings.game().id());
            GlyphFont glyphs = GlyphFont.load(glyphFile);
            BattleView view = new BattleView(settings, new MatchupCalculator(ruleset), store, this::showStartView);
            recognizer = await(ocr);
            BattleScanner scanner = new BattleScanner(recognizer, new NameMatcher(ruleset, settings.language(), settings.game().region()),
                    settings.game().capitalNames(), settings.game().floatingNames(), settings.game().requireCapitalStart(),
                    glyphs, settings.game().nameColors());
            BattleMonitor monitor = new BattleMonitor(new RobotScreenSource(), settings.regions(), settings.ownRegions(), scanner,
                    update -> Platform.runLater(() -> view.show(update)));
            view.setOnScanNow(monitor::scanNow);
            view.setOnReset(monitor::reset);
            view.setCaptureSupplier(monitor::lastCaptures);
            view.setOnTeamChange(monitor::setTeam);

            ScheduledExecutorService saver = Executors.newSingleThreadScheduledExecutor(runnable -> {
                Thread thread = new Thread(runnable, "glyph-saver");
                thread.setDaemon(true);
                return thread;
            });
            session = new Session(monitor, recognizer, glyphs, glyphFile, saver);
            saver.scheduleWithFixedDelay(session::saveGlyphs, GLYPH_SAVE_INTERVAL.toSeconds(), GLYPH_SAVE_INTERVAL.toSeconds(),
                    TimeUnit.SECONDS);
            stage.getScene().setRoot(view);
            applyMinSize(Theme.MIN_WIDTH, Theme.MIN_HEIGHT);
            monitor.start(SCAN_INTERVAL);
        } catch (IOException | AWTException | RuntimeException e) {
            if (recognizer != null) {
                recognizer.close();
            } else {
                ocr.thenAccept(TextRecognizer::close); // still loading: closed once it is ready
            }
            showError("Cannot start " + settings.game().name(), e);
        }
    }

    /** The OCR engine once it is loaded; its loading error as thrown. */
    private static TextRecognizer await(CompletableFuture<TextRecognizer> ocr) throws IOException {
        try {
            return ocr.join();
        } catch (CompletionException e) {
            if (e.getCause() instanceof IOException io) {
                throw io;
            }
            if (e.getCause() instanceof RuntimeException runtime) {
                throw runtime;
            }
            throw e;
        }
    }

    @Override
    public void stop() {
        try {
            WindowState.save(stage, store);
        } catch (RuntimeException e) {
            LOG.log(System.Logger.Level.WARNING, "Could not save the window position", e); // never block closing
        }
        closeSession();
    }

    private void closeSession() {
        if (session != null) {
            session.close();
            session = null;
        }
    }

    private void showError(String title, Exception e) {
        Theme.showError(stage, title, e.getMessage());
    }

    /**
     * Resources that live as long as one game is being watched. The monitor stops before the learned letter shapes are
     * saved a last time and the OCR engine closes.
     */
    private record Session(BattleMonitor monitor, TextRecognizer recognizer, GlyphFont glyphs, Path glyphFile,
                           ScheduledExecutorService saver) implements AutoCloseable {
        @Override
        public void close() {
            try {
                saver.shutdownNow();
                monitor.close();
                saveGlyphs();
            } finally {
                recognizer.close(); // also if stopping the monitor failed: the native engine must be freed
            }
        }

        private void saveGlyphs() {
            try {
                glyphs.save(glyphFile);
            } catch (IOException | RuntimeException e) {
                // Only a cache: the shapes are learned again in the next battles.
                LOG.log(System.Logger.Level.WARNING, "Could not save the learned letter shapes to " + glyphFile, e);
            }
        }
    }
}
