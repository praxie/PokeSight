package de.alorbach.pokesight.battle;

import de.alorbach.pokesight.ocr.Word;
import de.alorbach.pokesight.ruleset.Language;
import de.alorbach.pokesight.ruleset.RulesetLoader;
import org.junit.jupiter.api.Test;

import java.awt.image.BufferedImage;
import java.util.List;

import static org.assertj.core.api.Assertions.assertThat;

class BattleScannerTest {

    private static final BufferedImage SCREEN = new BufferedImage(256, 192, BufferedImage.TYPE_INT_RGB);

    private final FakeRecognizer recognizer = new FakeRecognizer();
    private final NameMatcher matcher = new NameMatcher(RulesetLoader.load("gen4"), Language.EN);
    private final BattleScanner scanner = new BattleScanner(recognizer, matcher, false);

    @Test
    void gamesWithCapitalNamesIgnoreMixedCaseText() {
        BattleScanner capitals = new BattleScanner(recognizer, matcher, true);
        recognizer.showLines("public void Gengar() Lv32", "GENGAR Lv32");

        assertThat(capitals.scan(SCREEN)).singleElement().satisfies(sighting -> {
            assertThat(sighting.text()).isEqualTo("GENGAR Lv32");
            assertThat(sighting.pokemon()).isEqualTo(PokemonId.of(94));
        });
    }

    @Test
    void recognizesMostlyCapitalWords() {
        assertThat(BattleScanner.isMostlyCapitals("GENGAR")).isTrue();
        assertThat(BattleScanner.isMostlyCapitals("ELEGTABUZ2")).isTrue();
        assertThat(BattleScanner.isMostlyCapitals("MR.")).isTrue();
        assertThat(BattleScanner.isMostlyCapitals("Gengar")).isFalse();
        assertThat(BattleScanner.isMostlyCapitals("gengar")).isFalse();
        assertThat(BattleScanner.isMostlyCapitals("123")).isFalse();
    }

    @Test
    void floatingNamesStartWithACapital() {
        BattleScanner floating = new BattleScanner(recognizer, matcher, false, true);

        assertThat(floating.toSighting(words("ar", "Lok"))).isEmpty(); // scene noise, not Arbok
        assertThat(floating.toSighting(words("* ae", "ra"))).isEmpty(); // not Abra
        assertThat(floating.toSighting(words("lgglybuff"))).map(Sighting::pokemon).contains(PokemonId.of(174)); // l for I
        assertThat(floating.toSighting(words("Slow", "oe"))).map(Sighting::pokemon).contains(PokemonId.of(79)); // split
        assertThat(scanner.toSighting(words("ar", "Lok"))).map(Sighting::pokemon).contains(PokemonId.of(24)); // boxes: any case
    }

    private static List<Word> words(String... texts) {
        List<Word> words = new java.util.ArrayList<>();
        int x = 0;
        for (String text : texts) {
            words.add(new Word(text, x, 0, x + 10 * text.length(), 10));
            x += 10 * text.length() + 10;
        }
        return words;
    }

    @Test
    void readsTheName() {
        recognizer.showLines("GENGAR Lv32");

        assertThat(scanner.scan(SCREEN)).containsExactly(new Sighting("GENGAR Lv32", PokemonId.of(94)));
    }

    @Test
    void readsBothOpponentsOfADoubleBattle() {
        recognizer.showLines("ZUBAT Lv. 12", "GEODUDE L 14");

        assertThat(scanner.scan(SCREEN)).extracting(Sighting::pokemon)
                .containsExactly(PokemonId.of(41), PokemonId.of(74));
    }

    @Test
    void rejectsSingleVariantFalsePositives() {
        Sighting seel = new Sighting("Seel", PokemonId.of(86));
        List<List<Sighting>> noisy = List.of(List.of(seel), List.of(), List.of(), List.of());
        List<List<Sighting>> confirmed = List.of(List.of(seel), List.of(seel), List.of(), List.of());

        assertThat(BattleScanner.best(noisy)).isEmpty();
        assertThat(BattleScanner.best(confirmed)).containsExactly(seel);
    }

    @Test
    void requireCapitalStartIgnoresLowercaseNoise() {
        BattleScanner strict = new BattleScanner(recognizer, matcher, false, false, true, null,
                de.alorbach.pokesight.ocr.ImagePreprocessor.DARK_AND_LIGHT);

        assertThat(strict.toSighting(words("ar", "Lok"))).isEmpty();
        assertThat(strict.toSighting(words("Pikachu"))).map(Sighting::pokemon).contains(PokemonId.of(25));
    }

    @Test
    void aNameOnlySomeVariantsReadIsKeptBesideTheOther() {
        Sighting swellow = new Sighting("SHELLOH", PokemonId.of(277));
        Sighting dodrio = new Sighting("DODRIO", PokemonId.of(85));
        Sighting bidoof = new Sighting("BIDOOF", PokemonId.of(399));
        List<List<Sighting>> readings = List.of(List.of(dodrio), List.of(dodrio), List.of(dodrio), List.of(dodrio),
                List.of(swellow, dodrio), List.of(swellow), List.of(bidoof, dodrio));

        assertThat(BattleScanner.best(readings)).containsExactly(swellow, dodrio); // Bidoof: read by one variant only
        assertThat(BattleScanner.best(List.of(List.of(dodrio), List.of(dodrio), List.of(bidoof, dodrio))))
                .containsExactly(dodrio);
    }

    @Test
    void toleratesNoiseWordsAndSplitNames() {
        recognizer.showLines("~ MR. MIME 9 Lu45");

        assertThat(scanner.scan(SCREEN)).extracting(Sighting::pokemon).containsExactly(PokemonId.of(122));
    }

    @Test
    void readsMisreadNamesNextToNumbers() {
        recognizer.showLines("ELEGTABUZ2 29"); // real OCR output for "ELECTABUZZ Lv39"

        assertThat(scanner.scan(SCREEN)).extracting(Sighting::pokemon).containsExactly(PokemonId.of(125));
    }

    @Test
    void skipsNameBoxesWhoseNameIsNotRead() {
        recognizer.showLines("QWXZRT Lv20", "GENGAR Lv32");

        assertThat(scanner.scan(SCREEN)).extracting(Sighting::pokemon).containsExactly(PokemonId.of(94));
    }

    @Test
    void ignoresTextWithoutName() {
        recognizer.showLines("What will", "FIGHT BAG RUN");

        assertThat(scanner.scan(SCREEN)).isEmpty();
    }

    @Test
    void groupsWordsIntoLinesByVerticalPosition() {
        List<Word> words = List.of(
                new Word("Lv5", 120, 2, 160, 22),
                new Word("STARLY", 0, 0, 100, 20),
                new Word("BIDOOF", 0, 50, 100, 70));

        assertThat(BattleScanner.lines(words))
                .extracting(line -> line.stream().map(Word::text).toList())
                .containsExactly(List.of("STARLY", "Lv5"), List.of("BIDOOF"));
    }
}
