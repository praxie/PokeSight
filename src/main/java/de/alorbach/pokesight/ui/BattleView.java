package de.alorbach.pokesight.ui;

import de.alorbach.pokesight.battle.BattleMonitor;
import de.alorbach.pokesight.battle.NameMatcher;
import de.alorbach.pokesight.battle.PokemonId;
import de.alorbach.pokesight.catching.CatchAdvice;
import de.alorbach.pokesight.catching.Pokedex;
import de.alorbach.pokesight.game.GameDefinition;
import de.alorbach.pokesight.game.GameLearnsets;
import de.alorbach.pokesight.matchup.EnemyAnalysis;
import de.alorbach.pokesight.matchup.MatchupCalculator;
import de.alorbach.pokesight.matchup.MovePool;
import de.alorbach.pokesight.matchup.Team;
import de.alorbach.pokesight.ruleset.Language;
import de.alorbach.pokesight.settings.SettingsStore;
import de.alorbach.pokesight.sprite.SpriteCache;
import javafx.geometry.Pos;
import javafx.geometry.VPos;
import javafx.scene.Node;
import javafx.scene.control.Button;
import javafx.scene.control.ComboBox;
import javafx.scene.control.Label;
import javafx.scene.control.ScrollPane;
import javafx.scene.control.ToggleButton;
import javafx.scene.control.Tooltip;
import javafx.scene.input.KeyCode;
import javafx.scene.input.KeyEvent;
import javafx.scene.input.MouseButton;
import javafx.scene.layout.BorderPane;
import javafx.scene.layout.ColumnConstraints;
import javafx.scene.layout.FlowPane;
import javafx.scene.layout.GridPane;
import javafx.scene.layout.HBox;
import javafx.scene.layout.Priority;
import javafx.scene.layout.Region;
import javafx.scene.layout.RowConstraints;
import javafx.scene.layout.StackPane;
import javafx.scene.layout.VBox;
import javafx.stage.Stage;
import javafx.stage.Window;

import java.awt.image.BufferedImage;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.Objects;
import java.util.Optional;
import java.util.concurrent.CancellationException;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CompletionException;
import java.util.function.Consumer;
import java.util.function.Supplier;
import java.util.stream.Stream;

/**
 * Live view: one card per opposing Pokémon. The user can force a scan, correct a misread Pokémon, add one by hand,
 * set their team, pick which team members are out (read from their own name boxes if those areas are selected; two
 * in a double battle) and check
 * what the scan captured. In borderless mode only the cards remain and fill the window
 * (one opponent: all of it, two: one half each). Wire the actions with the {@code setOn...} methods; all methods
 * must be called on the JavaFX thread.
 */
public final class BattleView extends BorderPane {

    private static final System.Logger LOG = System.getLogger(BattleView.class.getName());
    /** Opponents side by side: a double battle shows its two opponents left and right. */
    private static final int COLUMNS = 2;
    /** Room for "Add Pokémon…" at the default window width with both "Out" choices shown. */
    private static final double ADD_FIELD_MIN_WIDTH = 110;
    private static final double STATUS_HIDE_WIDTH = 740;
    private static final double TITLE_HIDE_WIDTH = 600;

    private final MatchupCalculator calculator;
    private final Language language;
    private final String gameId;
    private final GameDefinition game;
    private final SettingsStore store;
    private final SpriteLibrary sprites;
    private final List<SearchField.Option<PokemonId>> pokemonOptions;
    private final BattleBoard board = new BattleBoard();
    private final Label status = new Label("Starting…");
    private final ToggleButton alwaysOnTop = new ToggleButton("Always on top");
    private final ToggleButton borderless = new ToggleButton("Borderless");
    /** The game's learnsets for the team editor, loaded in the background; empty for games without them. */
    private final CompletableFuture<Optional<MovePool>> movePool;
    private final Node top;
    private final GridPane cards = new GridPane();
    private final ScrollPane cardsScroll = new ScrollPane(cards);
    private final VBox compactCards = new VBox();
    /** Borderless mode: the cards plus a button bar that shows while the mouse is over the window. */
    private final StackPane compactRoot = new StackPane();
    private final VBox emptyState;
    private final boolean terastal;
    private final CatchAdvice catchAdvice;
    /** Which team member is out: set by the scan of the own name box or by the user. */
    private final ComboBox<ActiveChoice> activeChoice = new ComboBox<>();
    /** The second one in a double battle; shown when two opponents are on the board or one is chosen. */
    private final ComboBox<ActiveChoice> partnerChoice = new ComboBox<>();
    private List<PokemonId> lastReadActive = List.of();

    private Team team;
    /** Evolutions the player undid in the team editor: not applied again from battle readings. */
    private List<Team.Evolution> declinedEvolutions;
    private Runnable onScanNow = () -> { };
    private Runnable onReset = () -> { };
    private Supplier<List<BufferedImage>> captures = List::of;
    private Consumer<NameMatcher.Preferred> onTeamChange = team -> { };
    private double dragX;
    private double dragY;

    public BattleView(SessionSettings settings, MatchupCalculator calculator, SettingsStore store, Runnable onBack) {
        this.calculator = calculator;
        this.language = settings.language();
        this.gameId = settings.game().id();
        this.game = settings.game();
        this.store = store;
        this.sprites = new SpriteLibrary(SpriteCache.forGame(settings.game()).orElse(null), calculator.ruleset());
        this.pokemonOptions = SearchField.pokemon(calculator.ruleset(), language);
        this.team = store.game(gameId).toTeam();
        this.declinedEvolutions = store.game(gameId).toDeclinedEvolutions();
        this.terastal = settings.game().terastal();
        this.catchAdvice = CatchAdvice.forGame(settings.game(), calculator.ruleset(), language);
        // Up to a few hundred KB of YAML per game (more with MODERN POKéMON): read before the team editor needs it.
        this.movePool = CompletableFuture.supplyAsync(() -> GameLearnsets.load(settings.game(), settings.options(), calculator.ruleset()),
                task -> Thread.ofVirtual().name("learnsets").start(task));
        getStyleClass().add("battle-view");

        top = new VBox(header(onBack), actionBar());
        setTop(top);
        widthProperty().addListener((obs, old, width) -> fitHeader(width.doubleValue()));
        cards.getStyleClass().add("cards");
        cardsScroll.setFitToWidth(true);
        cardsScroll.setFitToHeight(true); // short cards are stretched to the bottom; taller content scrolls
        compactCards.getStyleClass().add("compact-view");
        setUpBorderlessControls();

        Label emptyTitle = new Label("Waiting for a battle");
        emptyTitle.getStyleClass().add("empty-title");
        Label emptyText = new Label("Start a battle, press Scan now, or add a Pokémon.");
        emptyText.getStyleClass().add("empty-text");
        Node ball = PokeBall.of(72);
        ball.setOpacity(0.35);
        emptyState = new VBox(ball, emptyTitle, emptyText);
        emptyState.getStyleClass().add("empty-state");
        emptyState.setAlignment(Pos.CENTER);
        VBox.setVgrow(emptyState, Priority.ALWAYS);
        render();
        activeChoice.valueProperty().addListener((obs, old, chosen) -> render());
        partnerChoice.valueProperty().addListener((obs, old, chosen) -> render());
        sprites.downloadMissing(this::render); // first start: the cards get their sprites once the download is done
    }

    private Node header(Runnable onBack) {
        status.getStyleClass().add("status-pill");
        alwaysOnTop.getStyleClass().addAll("ghost", "small");
        alwaysOnTop.selectedProperty().addListener((obs, old, selected) -> stage().ifPresent(stage -> stage.setAlwaysOnTop(selected)));
        borderless.getStyleClass().addAll("ghost", "small");
        borderless.selectedProperty().addListener((obs, old, selected) -> setBorderless(selected));
        if (!TitleBar.extendedWindowsEnabled()) {
            borderless.setDisable(true);
            borderless.setTooltip(new Tooltip("Needs -Djavafx.enablePreview=true (set by the Gradle run and the packaged app)"));
        }
        Button back = new Button("Change game");
        back.getStyleClass().addAll("ghost", "small");
        back.setOnAction(event -> onBack.run());
        return TitleBar.of("PokeSight", null, status, alwaysOnTop, borderless, back);
    }

    private void fitHeader(double width) {
        boolean showStatus = width >= STATUS_HIDE_WIDTH;
        status.setVisible(showStatus);
        status.setManaged(showStatus);
        Node title = top.lookup(".app-title");
        if (title != null) {
            boolean showTitle = width >= TITLE_HIDE_WIDTH;
            title.setVisible(showTitle);
            title.setManaged(showTitle);
        }
    }

    private FlowPane actionBar() {
        Button scanNow = new Button("Scan now");
        scanNow.getStyleClass().add("accent");
        scanNow.setOnAction(event -> onScanNow.run());
        Button clear = new Button("Clear");
        clear.setOnAction(event -> clear());
        Button teamButton = new Button("Team");
        teamButton.setOnAction(event -> editTeam());
        Button preview = new Button("Capture preview");
        preview.setOnAction(event -> CapturePreview.show(getScene().getWindow(), captures));
        SearchField<PokemonId> add = new SearchField<>(pokemonOptions, "Add Pokémon…", false, pokemon -> {
            board.add(pokemon);
            render();
        });
        activeChoice.getStyleClass().add("active-choice");
        activeChoice.setTooltip(new Tooltip("Your Pokémon on the field: its moves are marked, its best move in bold. "
                + "Read from your own name box if its area is selected on the start screen."));
        partnerChoice.getStyleClass().add("active-choice");
        partnerChoice.setTooltip(new Tooltip("Your second Pokémon in a double battle. Read from your own name boxes if "
                + "the double battle area is selected on the start screen."));
        refreshActiveChoices();
        Label out = new Label("Out:");
        out.getStyleClass().add("action-label");
        // A narrow window shortens only the search field, never the buttons or the "Out" choices to "...".
        for (Region fixed : List.of(scanNow, clear, teamButton, preview, out, activeChoice, partnerChoice)) {
            fixed.setMinWidth(Region.USE_PREF_SIZE);
        }
        add.setMinWidth(ADD_FIELD_MIN_WIDTH);
        FlowPane bar = new FlowPane(scanNow, clear, teamButton, preview, out, activeChoice, partnerChoice, add);
        bar.getStyleClass().add("action-bar");
        bar.setAlignment(Pos.CENTER_LEFT);
        bar.prefWrapLengthProperty().bind(widthProperty().subtract(32));
        return bar;
    }

    /**
     * Borderless mode: a small button bar appears in the top right corner while the mouse is over the window;
     * Esc also leaves the mode, and dragging the cards moves the window.
     */
    private void setUpBorderlessControls() {
        Button leave = new Button("Exit borderless");
        leave.setOnAction(event -> borderless.setSelected(false));
        ToggleButton onTop = new ToggleButton("Always on top");
        onTop.selectedProperty().bindBidirectional(alwaysOnTop.selectedProperty());
        Button scan = new Button("Scan now");
        scan.setOnAction(event -> onScanNow.run());
        Button clearButton = new Button("Clear");
        clearButton.setOnAction(event -> clear());
        Button teamButton = new Button("Team");
        teamButton.setOnAction(event -> editTeam());
        FlowPane hoverBar = new FlowPane(scan, clearButton, teamButton, onTop, leave);
        hoverBar.setAlignment(Pos.CENTER_RIGHT);
        hoverBar.setHgap(6);
        hoverBar.setVgap(4);
        hoverBar.getChildren().forEach(button -> {
            button.getStyleClass().addAll("ghost", "small");
            if (button instanceof Region r) {
                r.setMinWidth(Region.USE_PREF_SIZE);
            }
        });
        hoverBar.getStyleClass().add("hover-bar");
        hoverBar.setMaxHeight(Region.USE_PREF_SIZE);
        hoverBar.maxWidthProperty().bind(compactRoot.widthProperty());
        hoverBar.prefWrapLengthProperty().bind(compactRoot.widthProperty());
        hoverBar.setVisible(false);
        StackPane.setAlignment(hoverBar, Pos.TOP_RIGHT);
        compactRoot.getChildren().setAll(compactCards, hoverBar);
        compactRoot.hoverProperty().addListener((obs, old, hovering) -> hoverBar.setVisible(hovering));

        compactCards.setOnMousePressed(event -> stage().ifPresent(stage -> {
            dragX = event.getScreenX() - stage.getX();
            dragY = event.getScreenY() - stage.getY();
        }));
        compactCards.setOnMouseDragged(event -> {
            if (event.getButton() == MouseButton.PRIMARY) {
                stage().ifPresent(stage -> {
                    stage.setX(event.getScreenX() - dragX);
                    stage.setY(event.getScreenY() - dragY);
                });
            }
        });
        sceneProperty().addListener((obs, old, scene) -> {
            if (scene != null) {
                scene.addEventFilter(KeyEvent.KEY_PRESSED, event -> {
                    if (event.getCode() == KeyCode.ESCAPE && borderless.isSelected()) {
                        borderless.setSelected(false);
                        event.consume();
                    }
                });
            }
        });
    }

    private void setBorderless(boolean on) {
        setTop(on ? null : top);
        stage().ifPresent(stage -> {
            TitleBar.showWindowButtons(stage, !on);
            if (on) {
                stage.setMinWidth(Theme.BORDERLESS_MIN_WIDTH);
                stage.setMinHeight(Theme.BORDERLESS_MIN_HEIGHT);
            } else {
                stage.setMinWidth(Theme.MIN_WIDTH);
                stage.setMinHeight(Theme.MIN_HEIGHT);
                if (stage.getWidth() < Theme.MIN_WIDTH) {
                    stage.setWidth(Theme.MIN_WIDTH);
                }
                if (stage.getHeight() < Theme.MIN_HEIGHT) {
                    stage.setHeight(Theme.MIN_HEIGHT);
                }
            }
        });
        render();
    }

    private void editTeam() {
        TeamEditor.show(getScene().getWindow(), team, calculator.ruleset(), language, sprites,
                new TeamScan(store, game, calculator.ruleset(), language), movePool(), saved -> {
            declinedEvolutions = declinedAfterEdit(saved);
            Theme.saveOrWarn(getScene().getWindow(), () -> store.saveGame(gameId,
                    store.game(gameId).withTeam(saved).withDeclinedEvolutions(declinedEvolutions)));
            useTeam(saved);
        });
    }

    /** The learnsets, waiting for them if they are still loading; empty (the editor works without) if they failed. */
    private Optional<MovePool> movePool() {
        try {
            return movePool.join();
        } catch (CompletionException | CancellationException e) {
            LOG.log(System.Logger.Level.WARNING, "Learnsets of " + gameId + " not loaded", e);
            return Optional.empty();
        }
    }

    /**
     * The declined evolutions after the player saved {@code saved}: a member changed back to an earlier stage (Kirlia
     * to Ralts) is declined; one the player evolved by hand (Kirlia in the team again) no longer is.
     */
    private List<Team.Evolution> declinedAfterEdit(Team saved) {
        List<Team.Evolution> declined = new ArrayList<>(declinedEvolutions);
        declined.removeIf(evolution -> saved.species().contains(evolution.toSpecies()));
        team.undoneEvolutions(saved, Pokedex.shared()).stream().filter(evolution -> !declined.contains(evolution)).forEach(declined::add);
        return List.copyOf(declined);
    }

    /** Shows the best moves of this team (not saved; see {@link #editTeam}). */
    void useTeam(Team newTeam) {
        team = newTeam;
        onTeamChange.accept(ownNames(team));
        refreshActiveChoices();
        render();
    }

    /**
     * A team member read under the name of a later stage has evolved: the saved team follows, keeping its moves, so
     * the team need not be edited; unless the player undid that evolution before (see {@link #declinedAfterEdit}). Only called for single battles: in a double battle the second own name box may
     * show an ally's Pokémon (Platinum Together is multiplayer), which must not replace a team member.
     */
    private void adoptEvolution(PokemonId read) {
        Optional<Team> evolved = team.withEvolution(read, Pokedex.shared(), declinedEvolutions);
        if (evolved.isEmpty()) {
            return;
        }
        String before = team.members().stream()
                .filter(member -> !evolved.get().members().contains(member))
                .findFirst()
                .map(member -> pokemonName(member.pokemon()))
                .orElse("?");
        Window owner = getScene() == null ? null : getScene().getWindow();
        Theme.saveOrWarn(owner, () -> store.saveGame(gameId, store.game(gameId).withTeam(evolved.get())));
        useTeam(evolved.get());
        status.setText(before + " evolved into " + pokemonName(read) + ": team updated");
    }

    private String pokemonName(PokemonId pokemon) {
        return calculator.ruleset().findSpecies(pokemon.speciesId())
                .map(species -> species.form(pokemon.form()).name(language))
                .orElse("?");
    }

    /** One entry of the "Out:" choice; a null Pokémon means unknown. */
    private record ActiveChoice(PokemonId pokemon, String label) {
        @Override
        public String toString() {
            return label;
        }
    }

    /** The team members to pick from; keeps the choices of members that are still in the team. */
    private void refreshActiveChoices() {
        PokemonId selected = chosen(activeChoice);
        PokemonId partner = chosen(partnerChoice);
        List<ActiveChoice> choices = new ArrayList<>();
        choices.add(new ActiveChoice(null, "—"));
        for (Team.Member member : team.members()) {
            calculator.ruleset().findSpecies(member.pokemon().speciesId())
                    .map(species -> species.form(member.pokemon().form()).name(language))
                    .ifPresent(name -> choices.add(new ActiveChoice(member.pokemon(), name)));
        }
        activeChoice.getItems().setAll(choices);
        partnerChoice.getItems().setAll(choices);
        select(activeChoice, selected);
        select(partnerChoice, partner);
        activeChoice.setDisable(team.isEmpty());
        partnerChoice.setDisable(team.members().size() < 2);
    }

    /** Selects the Pokémon read in the own name boxes: the first in the first choice, the second (if any) in the other. */
    private void selectActive(List<PokemonId> pokemon) {
        select(activeChoice, pokemon.isEmpty() ? null : pokemon.getFirst());
        select(partnerChoice, pokemon.size() < 2 ? null : pokemon.get(1));
    }

    /**
     * Selects the team member that is this Pokémon. The battle name box shows only the species name, so a scanned
     * Pokémon has the base (or regional) form: without an exact match, the only team member of that species is taken.
     */
    private static void select(ComboBox<ActiveChoice> choice, PokemonId pokemon) {
        List<ActiveChoice> items = choice.getItems();
        Optional<ActiveChoice> exact = items.stream().filter(item -> Objects.equals(item.pokemon(), pokemon)).findFirst();
        List<ActiveChoice> sameSpecies = pokemon == null ? List.of() : items.stream()
                .filter(item -> item.pokemon() != null && item.pokemon().speciesId() == pokemon.speciesId())
                .toList();
        choice.setValue(exact.orElse(sameSpecies.size() == 1 ? sameSpecies.getFirst() : items.getFirst()));
    }

    private static PokemonId chosen(ComboBox<ActiveChoice> choice) {
        return choice.getValue() == null ? null : choice.getValue().pokemon();
    }

    /** The team members on the field, chosen or read; at most two, without repeats. */
    private List<PokemonId> activePokemon() {
        return Stream.of(chosen(activeChoice), chosen(partnerChoice)).filter(Objects::nonNull).distinct().toList();
    }

    /** Same as the Borderless toggle in the title bar. */
    void selectBorderless(boolean on) {
        borderless.setSelected(on);
    }

    private void clear() {
        board.clear();
        render();
        onReset.run();
    }

    public void setOnScanNow(Runnable action) {
        this.onScanNow = action;
    }

    public void setOnReset(Runnable action) {
        this.onReset = action;
    }

    public void setCaptureSupplier(Supplier<List<BufferedImage>> supplier) {
        this.captures = supplier;
    }

    /**
     * @param listener gets the team's species and nicknames now and whenever the team changes (for reading the own
     *                 name boxes)
     */
    public void setOnTeamChange(Consumer<NameMatcher.Preferred> listener) {
        this.onTeamChange = Objects.requireNonNull(listener);
        listener.accept(ownNames(team));
    }

    /** What the own name boxes may show of the team: its species, or a member's nickname. */
    private static NameMatcher.Preferred ownNames(Team team) {
        return new NameMatcher.Preferred(team.species(), team.nicknames());
    }

    public void show(BattleMonitor.Update update) {
        status.setText(update.message());
        status.getStyleClass().removeIf(style -> style.startsWith("state-"));
        status.getStyleClass().add("state-" + update.state().name().toLowerCase(Locale.ROOT).replace('_', '-'));
        // Newly read own Pokémon replace the choices; the user's choices stay until the scan reads others.
        if (!update.active().isEmpty() && !update.active().equals(lastReadActive)) {
            if (update.active().size() == 1) {
                adoptEvolution(update.active().getFirst());
            }
            selectActive(update.active());
        } else if (update.state() == BattleMonitor.State.WAITING && !lastReadActive.isEmpty()) {
            selectActive(List.of()); // the battle is over
        }
        lastReadActive = update.active();
        List<BattleBoard.Entry> before = board.entries();
        board.update(update.state(), update.foes());
        // Rebuilding the cards would close a search field the user is typing in; only do it when they change.
        if (!board.entries().equals(before)) {
            render();
        }
    }

    private void render() {
        // The second "Out" choice only matters with two opponents (double battle) or once it is set.
        boolean partnerShown = board.entries().size() >= 2 || chosen(partnerChoice) != null;
        partnerChoice.setVisible(partnerShown);
        partnerChoice.setManaged(partnerShown);
        boolean compact = borderless.isSelected();
        PokemonCard.Context context = new PokemonCard.Context(calculator.ruleset(), language, pokemonOptions, !team.isEmpty(),
                sprites::image, terastal, activePokemon(), catchAdvice);
        List<Node> enemyCards = new ArrayList<>();
        for (BattleBoard.Entry entry : board.entries()) {
            Optional<EnemyAnalysis> analysis = calculator.analyze(entry.pokemon(), language, team, entry.tera());
            PokemonCard card = new PokemonCard(entry, analysis, sprites.image(entry.pokemon()), context, compact,
                    chosen -> {
                        board.change(entry, chosen);
                        render();
                    },
                    entry.added() ? () -> {
                        board.remove(entry);
                        render();
                    } : null,
                    type -> {
                        board.terastallize(entry, type);
                        render();
                    });
            // Borderless: each opponent gets an equal share of the window, all of it or one half each.
            enemyCards.add(compact ? new FitPane(card) : card);
        }
        if (compact) {
            GridPane grid = new GridPane();
            grid.getStyleClass().add("compact-grid");
            arrange(grid, enemyCards, true);
            VBox.setVgrow(grid, Priority.ALWAYS);
            compactCards.getChildren().setAll(enemyCards.isEmpty() ? List.of(emptyState) : List.of(grid));
            cards.getChildren().clear();
            setCenter(compactRoot);
        } else {
            compactCards.getChildren().clear();
            arrange(cards, enemyCards, false);
            setCenter(enemyCards.isEmpty() ? emptyState : cardsScroll);
        }
    }

    /**
     * Side by side in equal columns: one opponent fills the width, two (double battle) stand left and right, more
     * (triple battles, hordes) continue in rows of {@value #COLUMNS}.
     *
     * @param fillHeight rows share the height equally (borderless); otherwise they grow from the cards' heights
     */
    static void arrange(GridPane grid, List<Node> nodes, boolean fillHeight) {
        grid.getChildren().clear();
        grid.getColumnConstraints().clear();
        grid.getRowConstraints().clear();
        int columns = Math.max(1, Math.min(COLUMNS, nodes.size()));
        for (int column = 0; column < columns; column++) {
            ColumnConstraints constraints = new ColumnConstraints();
            constraints.setPercentWidth(100.0 / columns);
            constraints.setHgrow(Priority.ALWAYS);
            constraints.setFillWidth(true);
            grid.getColumnConstraints().add(constraints);
        }
        int rows = (nodes.size() + columns - 1) / columns;
        for (int row = 0; row < rows; row++) {
            RowConstraints constraints = new RowConstraints();
            constraints.setValignment(VPos.TOP);
            constraints.setVgrow(Priority.ALWAYS); // the cards fill the window, also when they are shorter
            constraints.setFillHeight(true);
            if (fillHeight) {
                constraints.setPercentHeight(100.0 / rows);
            }
            grid.getRowConstraints().add(constraints);
        }
        for (int i = 0; i < nodes.size(); i++) {
            Node node = nodes.get(i);
            if (node instanceof Region region) {
                region.setMaxWidth(Double.MAX_VALUE);
                region.setMinWidth(0);
                region.setMaxHeight(Double.MAX_VALUE);
            }
            grid.add(node, i % columns, i / columns);
        }
    }

    private Optional<Stage> stage() {
        return getScene() != null && getScene().getWindow() instanceof Stage stage ? Optional.of(stage) : Optional.empty();
    }
}
