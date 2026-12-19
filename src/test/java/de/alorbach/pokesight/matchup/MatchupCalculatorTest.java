package de.alorbach.pokesight.matchup;

import de.alorbach.pokesight.battle.PokemonId;
import de.alorbach.pokesight.matchup.EnemyAnalysis.SwitchIn;
import de.alorbach.pokesight.ruleset.Language;
import de.alorbach.pokesight.ruleset.Ruleset;
import de.alorbach.pokesight.ruleset.RulesetLoader;
import org.junit.jupiter.api.Test;

import java.util.List;
import java.util.Optional;

import static de.alorbach.pokesight.ruleset.PokemonType.*;
import static org.assertj.core.api.Assertions.assertThat;
import static org.assertj.core.api.Assertions.entry;
import static org.assertj.core.api.Assertions.offset;
import static org.assertj.core.api.Assertions.tuple;

class MatchupCalculatorTest {

    private static final PokemonId PIKACHU = PokemonId.of(25);
    private static final PokemonId GENGAR = PokemonId.of(94);
    private static final PokemonId MONFERNO = PokemonId.of(391);
    private static final PokemonId GARCHOMP = PokemonId.of(445);
    private static final int THUNDERBOLT = 85;  // Electric, 95, special
    private static final int QUICK_ATTACK = 98; // Normal, 40, physical
    private static final int EMBER = 52;        // Fire, 40, special
    private static final int MACH_PUNCH = 183;  // Fighting, 40, physical
    private static final Ruleset GEN4 = RulesetLoader.load("gen4");

    private final MatchupCalculator calculator = new MatchupCalculator(GEN4);
    private final Team team = new Team(List.of(
            new Team.Member(PIKACHU, List.of(THUNDERBOLT, QUICK_ATTACK)),
            new Team.Member(MONFERNO, List.of(EMBER, MACH_PUNCH))));

    @Test
    void combinesDualTypes() {
        Matchup gyarados = analyze(130, 0, Language.EN).matchup();

        assertThat(gyarados.typesWith(4)).containsExactly(ELECTRIC);
        assertThat(gyarados.typesWith(2)).containsExactly(ROCK);
        assertThat(gyarados.typesWith(0)).containsExactly(GROUND);
        assertThat(gyarados.typesWith(0.25)).isEmpty();
        assertThat(gyarados.typesWith(1)).isEmpty();
    }

    @Test
    void abilitiesAreNotCounted() {
        Matchup gengar = analyze(94, 0, Language.EN).matchup(); // Levitate in Gen 4: types alone count

        assertThat(gengar.typesWith(2)).containsExactlyInAnyOrder(GROUND, GHOST, PSYCHIC, DARK);
        assertThat(gengar.typesWith(0)).containsExactlyInAnyOrder(NORMAL, FIGHTING);

        Matchup shedinja = analyze(292, 0, Language.EN).matchup(); // Wonder Guard
        assertThat(shedinja.typesWith(2)).containsExactlyInAnyOrder(FIRE, FLYING, ROCK, GHOST, DARK);
        assertThat(shedinja.typesWith(0)).containsExactlyInAnyOrder(NORMAL, FIGHTING); // Water, Electric, ... hit normally
    }

    @Test
    void usesTypesAndNameOfAlternateForm() {
        EnemyAnalysis sandyWormadam = analyze(413, 1, Language.DE);

        assertThat(sandyWormadam.name()).isEqualTo("Burmadame (Sand)");
        assertThat(sandyWormadam.types()).containsExactly(BUG, GROUND);
        assertThat(sandyWormadam.matchup().typesWith(0)).containsExactly(ELECTRIC);
        assertThat(sandyWormadam.matchup().typesWith(2)).containsExactlyInAnyOrder(FIRE, WATER, ICE, FLYING);
    }

    @Test
    void resolvesGermanNames() {
        assertThat(analyze(130, 0, Language.DE).name()).isEqualTo("Garados");
    }

    @Test
    void includesBaseStatsAndTotal() {
        EnemyAnalysis gengar = analyze(94, 0, Language.EN);
        assertThat(gengar.stats()).containsExactly(60, 65, 60, 130, 75, 110);
        assertThat(gengar.stat(de.alorbach.pokesight.ruleset.Species.Stat.HP)).isEqualTo(60);
        assertThat(gengar.stat(de.alorbach.pokesight.ruleset.Species.Stat.SPECIAL_ATTACK)).isEqualTo(130);
        assertThat(gengar.stat(de.alorbach.pokesight.ruleset.Species.Stat.SPEED)).isEqualTo(110);
        assertThat(gengar.baseStatTotal()).isEqualTo(500);

        EnemyAnalysis sandyWormadam = analyze(413, 1, Language.EN);
        assertThat(sandyWormadam.stats()).containsExactly(60, 79, 105, 59, 85, 36);
        assertThat(sandyWormadam.baseStatTotal()).isEqualTo(424);
    }

    @Test
    void ranksTheTeamsMovesByPowerEffectivenessStabAndStats() {
        List<MoveOption> vsGyarados = analyze(130, 0, Language.EN).bestMoves();

        // Gyarados: Defense 79, Sp. Def 100. Pikachu: Attack 55, Sp. Atk 50. Monferno: Attack 78, Sp. Atk 78.
        assertThat(vsGyarados).extracting(MoveOption::moveId, MoveOption::effectiveness, MoveOption::stab)
                .containsExactly(
                        tuple(THUNDERBOLT, 4.0, true),   // 95 x 4 x 1.5 x 50/100 = 285
                        tuple(MACH_PUNCH, 0.5, true),    // 40 x 0.5 x 1.5 x 78/79 = 29.6
                        tuple(QUICK_ATTACK, 1.0, false), // 40 x 1 x 55/79 = 27.8 (Normal move: no STAB for Pikachu)
                        tuple(EMBER, 0.5, true));        // 40 x 0.5 x 1.5 x 78/100 = 23.4
        assertThat(vsGyarados).extracting(MoveOption::score).satisfiesExactly(
                score -> assertThat(score).isCloseTo(285, offset(0.01)),
                score -> assertThat(score).isCloseTo(29.62, offset(0.01)),
                score -> assertThat(score).isCloseTo(27.85, offset(0.01)),
                score -> assertThat(score).isCloseTo(23.4, offset(0.01)));
        assertThat(vsGyarados.getFirst().user()).isEqualTo(PIKACHU);
    }

    @Test
    void movesWithoutEffectScoreZero() {
        List<MoveOption> vsGengar = analyze(94, 0, Language.EN).bestMoves();

        assertThat(vsGengar.getFirst().moveId()).isEqualTo(THUNDERBOLT);
        assertThat(vsGengar).filteredOn(option -> option.moveId() == QUICK_ATTACK || option.moveId() == MACH_PUNCH)
                .allSatisfy(option -> assertThat(option.score()).isZero());
    }

    @Test
    void theBestSwitchInDealsTheMostDamageForTheDamageItTakes() {
        List<SwitchIn> vsGyarados = analyze(130, 0, Language.EN).switchIns(); // Water and Flying attacks

        // Gyarados: Attack 125, Sp. Atk 60. Pikachu: Defense 30, Sp. Def 40. Monferno: Defense 52, Sp. Def 52.
        assertThat(vsGyarados).extracting(SwitchIn::member, SwitchIn::worst).containsExactly(
                tuple(PIKACHU, 1.0),   // Water 1x, Flying 1/2x; Thunderbolt 4x: 285 / (1 x 125/30) = 68.4
                tuple(MONFERNO, 2.0)); // Water 2x, Flying 2x; Mach Punch: 29.6 / (2 x 125/52) = 6.2
        SwitchIn pikachu = vsGyarados.getFirst();
        assertThat(pikachu.taken()).containsExactly(entry(WATER, 1.0), entry(FLYING, 0.5));
        assertThat(pikachu.bestMove()).map(MoveOption::moveId).contains(THUNDERBOLT);
        assertThat(pikachu.damageTaken()).isCloseTo(125.0 / 30, offset(0.01));
        assertThat(pikachu.rating()).isCloseTo(285 / (125.0 / 30), offset(0.01));
        assertThat(vsGyarados.get(1).rating()).isCloseTo(29.62 / (2 * 125.0 / 52), offset(0.01));
    }

    @Test
    void withoutMovesTheSwitchInThatTakesTheLeastComesFirst() {
        Team noMoves = new Team(List.of(new Team.Member(MONFERNO, List.of()), new Team.Member(PIKACHU, List.of())));

        List<SwitchIn> vsGyarados = calculator.analyze(PokemonId.of(130), Language.EN, noMoves).orElseThrow().switchIns();

        assertThat(vsGyarados).extracting(SwitchIn::member).containsExactly(PIKACHU, MONFERNO);
        assertThat(vsGyarados).allSatisfy(switchIn -> {
            assertThat(switchIn.bestMove()).isEmpty();
            assertThat(switchIn.rating()).isZero();
        });
    }

    @Test
    void anImmuneSwitchInStillCompares() {
        Team withGengar = new Team(List.of(new Team.Member(GENGAR, List.of(THUNDERBOLT))));

        SwitchIn gengar = calculator.analyze(PokemonId.of(143), Language.EN, withGengar).orElseThrow() // Snorlax: Normal
                .switchIns().getFirst();

        assertThat(gengar.worst()).isZero();
        assertThat(gengar.damageTaken()).isPositive();
        assertThat(gengar.rating()).isPositive().isFinite();
        assertThat(gengar.dangerTypes()).isEmpty();
    }

    @Test
    void aSwitchInTakingTwiceOrMoreIsInDanger() {
        Team withGengar = new Team(List.of(new Team.Member(GENGAR, List.of())));
        Team withGarchomp = new Team(List.of(new Team.Member(GARCHOMP, List.of())));

        SwitchIn gengar = calculator.analyze(GARCHOMP, Language.EN, withGengar).orElseThrow().switchIns().getFirst();
        SwitchIn garchomp = calculator.analyze(PokemonId.of(471), Language.EN, withGarchomp).orElseThrow() // Glaceon: Ice
                .switchIns().getFirst();

        assertThat(gengar.taken()).containsEntry(GROUND, 2.0); // Levitate is not counted
        assertThat(gengar.dangerTypes()).containsExactly(GROUND);
        assertThat(garchomp.worst()).isEqualTo(EnemyAnalysis.ONE_HIT);
        assertThat(garchomp.dangerTypes()).containsExactly(ICE);
        assertThat(analyze(130, 0, Language.EN).switchIn(PIKACHU)).map(SwitchIn::dangerTypes).contains(List.of());
    }

    @Test
    void aTeraTypeReplacesItsTypesButNotItsAttacks() {
        EnemyAnalysis grassGyarados = calculator.analyze(PokemonId.of(130), Language.EN, team, GRASS).orElseThrow();

        assertThat(grassGyarados.tera()).isTrue();
        assertThat(grassGyarados.types()).containsExactly(GRASS);
        assertThat(grassGyarados.matchup().typesWith(2)).containsExactlyInAnyOrder(FIRE, ICE, POISON, FLYING, BUG);
        assertThat(grassGyarados.switchIns().getFirst().taken()).containsOnlyKeys(WATER, FLYING, GRASS);
    }

    @Test
    void skipsUnknownMovesAndPokemon() {
        Team broken = new Team(List.of(new Team.Member(PokemonId.of(9999), List.of(THUNDERBOLT)),
                new Team.Member(PIKACHU, List.of(99999))));

        assertThat(calculator.analyze(PokemonId.of(130), Language.EN, broken)).map(EnemyAnalysis::bestMoves).contains(List.of());
    }

    @Test
    void unknownSpeciesIsSkipped() {
        assertThat(calculator.analyze(PokemonId.of(9999), Language.EN, team)).isEmpty();
    }

    private EnemyAnalysis analyze(int species, int form, Language language) {
        Optional<EnemyAnalysis> analysis = calculator.analyze(new PokemonId(species, form), language, team);
        assertThat(analysis).isPresent();
        return analysis.get();
    }
}
