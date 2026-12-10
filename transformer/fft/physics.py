"""Stage 1: Fish Fillets physics (one `Room.ApplyMove`) as a looped transformer.

Tokens: a sink, the control token, one token per model (id 0 = empty, ids
1..M the level's models in file order, M+1 the border), and one token per cell
of the room plus a one-cell margin (margin cells always hold the border, as the
C# field reads "border" everywhere out of bounds).

The block's rules follow solver/src/FishFillets.Physics rule by rule:

  DEC      which unit the symbol drives (Room.Controls: DriveOrder/GoLeft/GoRight)
  RES/BLK  the push closure and its veto (Rules.CanMoveOthers/CanDir)
  COMMIT   Rules.MoveDirBrute: the pushed set gets this move's direction
  round    Room.Round SettleAll, repeated until nothing happens:
    RS     OccupyNewPos: every cell takes the id of the model moving into it
    DTH    CheckDeadFall / CheckDeadStress closures; HB = CheckDeadMove's
           IsOnHolderBacks for each item pushed onto a fish's back
    CS     ChangeState: turns, deaths, corpse countdown and removal
    FO     Fallout: fully-out models leave, models at the border step out
           (GetBorderDir = the same push closure, with power FIXED)
    ST     Landslip: the "stoned" closure; whatever is not stoned falls

Every closure is a pipelined fixpoint over the "touches" relation between
models: a model's lane flag is copied into its cells (occupant head), a cell
sees the lane in the neighbouring cell (neighbour head), the model collects
that from all its cells (model-any head) - three loops per hop. The control
token ends a closure after 4 quiet loops.
"""

from __future__ import annotations

import numpy as np

from .level import FIXED, HEAVY, Level
from .wsp import Geometry, Prog, aff, v_aff, v_const, v_copy, v_eq, v_min1, v_pos

POFF = 1024                      # model positions are stored with this offset
REMOVED = -1000                  # Room.ChangeRemove's X/Y
DEATH_ROUNDS = 14                # Room.DeathRemoveRounds
DIRS = ("L", "R", "U", "D")
DXY = {"L": (-1, 0), "R": (1, 0), "U": (0, -1), "D": (0, 1)}
OPP = {"L": "R", "R": "L", "U": "D", "D": "U"}

PHASES = [
    "INIT", "DEC1", "DEC2", "DEC3", "TURN_FAST", "TURN_SLOW", "FS1", "FS2", "FS3", "FS4", "FS5", "FS6",
    "RES_I1", "RES_I2", "RES", "BLK1", "BLK2", "COMMIT",
    "RS1", "RS2", "RS3",
    "DTH_I1", "DTH_I2", "DTH",
    "HB0", "HB1", "HB_I1", "HB_I2", "HB", "HB_D1", "HB_D2", "HB_D3",
    "DTH_D1", "DTH_D2", "DTH_D3",
    "CS", "CS2", "CS3",
    "FO1", "FO2", "FO3", "FO_D", "FO_EXIT", "FO_NEXT",
    "ST_I1", "ST_I2", "ST", "FALL", "FALL2",
    "DONE",
]

# model fields every cell keeps a copy of (refreshed every loop)
MODEL_COPIES = ["inR", "push", "gout", "border", "alive", "wall", "dL", "dR", "dU", "dD",
                "U1", "U2", "V1", "OW", "SP", "ST", "Z", "isr", "rem"]
# control fields every token reads every loop
BCAST = (["dirL", "dirR", "dirU", "dirD", "mL", "mR", "mU", "mD", "mS", "mB", "pp", "sel",
          "la_move", "la_fall", "ctx_fo", "k_F1", "k_F2", "k_S", "pbad_c"])


def build() -> Prog:
    p = Prog("physics")
    for f in ("cx", "cy", "c2", "occ", "occ2", "inroom", "eL", "eR", "eU", "eD", "ne",
              "mid", "mid2", "fish1", "fish2", "pw", "gout", "border", "isnull",
              "alive", "out", "lost", "left", "death", "px", "py", "w"):
        p.f(f)

    # ------------------------------------------------------------ heads --
    p.head_bcast({**{f"P_{ph}": f"ph_{ph}" for ph in PHASES}, **{f: f"b_{f}" for f in BCAST}})
    p.head_occupant({f: f"o_{f}" for f in MODEL_COPIES})
    nbfields = ["occ", "occ2", "c_rp", "c_gout", "c_dL", "c_dR", "c_dU", "c_dD", "inroom", "eL", "eR", "eU", "eD"]
    for d in DIRS:
        reads = {f: f"n{d}_{f}" for f in nbfields}
        if d == "D":      # below: the upward closures (what rests on a lane)
            reads.update({f: f"nD_{f}" for f in ("c_U1", "c_U2", "c_V1", "c_OW", "c_SP", "c_ST", "c_alive")})
        if d == "U":      # above: the downward closure of IsOnHolderBacks
            reads.update({f: f"nU_{f}" for f in ("c_Zr", "c_isr", "c_wall")})
        p.head_neighbor(*DXY[d], reads)
    pulses_cell = ("jR", "jU1", "jU2", "jV1", "jOW", "jSP", "jST", "jAF", "jZ", "jRS")
    for flag in pulses_cell:
        p.s(flag)
    for flag in pulses_cell + ("one", "eL", "eR", "eU", "eD"):
        p.head_model_any(flag, f"a_{flag}")
    pulses_model = ("chg", "blk", "kF1", "kF2", "kS", "pbad", "fallp", "fsbadm")
    p.s("fsbad")
    p.head_ctrl_any("fsbad", "any_fsbad", over="t_cell")
    p.head_ctrl_any("corpse", "any_corpse")
    for flag in pulses_model:
        p.s(flag)
    for flag in ("act", "turn", "cand", "gocand") + pulses_model:
        p.head_ctrl_any(flag, f"any_{flag}")
    p.head_ctrl_flagged("push", {"pw_push": "r_pp", "tL_sel": "r_tL", "tR_sel": "r_tR",
                                 "tU_sel": "r_tU", "tD_sel": "r_tD"})
    p.head_ctrl_minid("cand", "r_hb")
    p.head_ctrl_minid("gocand", "r_fo")

    cell, model, ctrl = "t_cell", "t_model", "t_ctrl"

    # ------------------------------------------------------- always-on --
    with p.when(cell):
        for f in MODEL_COPIES:
            p.rule(f"c_{f}", v_copy(f"o_{f}"))
        p.rule("c_rp", v_aff(aff(o_inR=1, o_push=1)))      # in the push set, or the pusher
        p.rule("c_Zr", v_aff(aff(o_Z=1, o_isr=1)))         # holder lane, or the candidate
        p.rule("c_moving", v_aff(aff(o_dL=1, o_dR=1, o_dU=1, o_dD=1)))
    with p.when(model):
        p.rule("wall", v_pos(aff(w=1, one=-2)))             # weight >= FIXED (Room.IsWall)
        p.rule("hw", v_pos(aff(w=1, one=-1)))               # weight >= HEAVY
        p.rule("moving", v_aff(aff(dL=1, dR=1, dU=1, dD=1)))
        p.rule("dpos", v_pos(aff(death=1)))
        p.rule("corpse", v_aff(aff(fish1=1, fish2=1, alive=-1, lost=-1)))
        p.rule("pw_push", v_copy("pw"), "push")             # pre-gated values for ctrl_flagged
        p.rule("pw_push", [], "!push")
        for d in DIRS:
            p.rule(f"t{d}_sel", v_copy(f"a_e{d}"), "push")
            p.rule(f"t{d}_sel", [], "!push")

    def same_rules():
        with p.when(cell):
            for d in DIRS:
                p.rule(f"same{d}", v_eq(aff(occ=1), aff((f"n{d}_occ", 1))))
            p.rule("ne", v_pos(aff(occ=1)))

    def goto(a, b, *lits):
        with p.when(ctrl):
            p.rule(f"P_{a}", [], *lits)
            p.rule(f"P_{b}", v_const(1), *lits)

    def quiet(name, after):
        """Control side of a pipelined closure: leave after 4 quiet loops. `any_chg`
        counts joins, so it is only used through values and negated literals."""
        K = 4096.0
        with p.when(ctrl, "!qd"):
            p.rule("q", [(1.0, aff(q=1, one=1, any_chg=-K))])                 # 0 on a join, else +1
            p.rule("qd", v_pos(aff(q=1, one=-2, any_chg=-K)))                # q >= 3 and quiet
        with p.when(ctrl, "qd"):
            p.rule("q", [])
            p.rule("qd", [])
            p.rule(f"P_{name}", [])
            p.rule(f"P_{after}", v_const(1))

    def shift_rules():
        """OccupyNewPos: every cell takes the id of the model moving into it."""
        recv = [(d, OPP[d]) for d in DIRS]     # a model moving d arrives from the cell at -d
        with p.when(cell, "inroom"):
            for d, b in recv:
                p.rule("occ", v_copy(f"n{b}_occ"), f"n{b}_c_d{d}")
                p.rule("occ2", v_copy(f"n{b}_occ2"), f"n{b}_c_d{d}")
            nolits = [f"!n{b}_c_d{d}" for d, b in recv]
            p.rule("occ", [], "c_moving", *nolits)
            p.rule("occ2", [], "c_moving", *nolits)
        with p.when(model):
            p.rule("px", v_copy("px", -1), "dL")
            p.rule("px", v_copy("px", 1), "dR")
            p.rule("py", v_copy("py", -1), "dU")
            p.rule("py", v_copy("py", 1), "dD")

    # ------------------------------------------------------------- INIT --
    with p.phase("INIT"):
        same_rules()
        goto("INIT", "DEC1")

    # -------------------------------------------------------------- DEC --
    with p.phase("DEC1"):
        with p.when(model, "alive", "!lost"):
            p.rule("act", v_const(1), "fish1", "b_mS")
            p.rule("act", v_const(1), "fish2", "b_mB")
        goto("DEC1", "DEC2")
    with p.phase("DEC2"):
        with p.when(model, "act"):
            p.rule("turn", v_const(1), "b_mL", "!left")
            p.rule("turn", v_const(1), "b_mR", "left")
            p.rule("push", v_const(1), "b_mU")
            p.rule("push", v_const(1), "b_mD")
            p.rule("push", v_const(1), "b_mL", "left")
            p.rule("push", v_const(1), "b_mR", "!left")
        goto("DEC2", "DEC3")
    with p.phase("DEC3"):
        with p.when(ctrl):
            p.rule("P_DEC3", [])
            # nothing drives: rejected (MakeMove false)
            p.rule("done", v_const(1), "!any_act")
            p.rule("P_DONE", v_const(1), "!any_act")
            # a turn: Room.TryFastMove flips at once unless a corpse is pending;
            # otherwise one settle round with lastAction = Move
            p.rule("ok", v_const(1), "any_act", "any_turn")
            p.rule("P_TURN_FAST", v_const(1), "any_act", "any_turn", "!any_corpse")
            p.rule("P_TURN_SLOW", v_const(1), "any_act", "any_turn", "any_corpse")
            # a push: first the fast-lane test (IsInertStep), else the full closure
            for d in DIRS:
                p.rule(f"dir{d}", v_copy(f"m{d}"), "any_act", "!any_turn")
            p.rule("P_FS1", v_const(1), "any_act", "!any_turn")
    with p.phase("TURN_FAST"):
        with p.when(model, "turn"):
            p.rule("left", v_aff(aff(one=1, left=-1)))
        with p.when(ctrl):
            p.rule("done", v_const(1))
        goto("TURN_FAST", "DONE")
    with p.phase("TURN_SLOW"):
        with p.when(model, "turn"):
            p.rule("rturn", v_const(1))
        with p.when(ctrl):
            p.rule("la_move", v_const(1))
        goto("TURN_SLOW", "RS1")
    # --- the fast lane (Room.IsInertStep): into open water, holding nothing up,
    #     and no goal model at the room's edge (the fish counted at its new place)
    with p.phase("FS1"):
        with p.when(cell, "c_push"):
            for d in DIRS:
                p.add("fsbad", v_pos(aff((f"n{d}_occ", 1))), f"b_dir{d}", f"!same{d}")      # occupied
                p.add("fsbad", v_const(1), f"b_dir{d}", f"!n{d}_inroom")                   # out of the room
                p.add("fsbad", v_min1(aff(*[(f"n{d}_e{e}", 1) for e in DIRS])), f"b_dir{d}")  # lands on the edge
            p.add("fsbad", v_pos(aff(nU_occ=1)), "!sameU", "!nU_c_wall")                    # holds something up
        with p.when(model, "gout", "!lost", "!push"):
            p.add("fsbadm", v_min1(aff(a_eL=1, a_eR=1, a_eU=1, a_eD=1)))
        goto("FS1", "FS2")
    with p.phase("FS2"):
        with p.when(ctrl):
            p.rule("P_FS2", [])
            p.rule("P_FS3", v_const(1), "!any_fsbad", "!any_fsbadm", "!any_corpse")
            p.rule("P_RES_I1", v_min1(aff(any_fsbad=1, any_fsbadm=1, any_corpse=1)))
    with p.phase("FS3"):            # MoveDirBrute for the fish alone
        with p.when(model, "push"):
            for d in DIRS:
                p.rule(f"d{d}", v_const(1), f"b_dir{d}")
        with p.when(ctrl):
            p.rule("ok", v_const(1))
        goto("FS3", "FS4")
    with p.phase("FS4"):            # cells refresh their copies of dir
        goto("FS4", "FS5")
    with p.phase("FS5"):
        shift_rules()
        goto("FS5", "FS6")
    with p.phase("FS6"):
        with p.when(model):
            for d in DIRS:
                p.rule(f"d{d}", [])
            p.rule("push", [])
        with p.when(ctrl):
            p.rule("done", v_const(1))
        goto("FS6", "DONE")

    # ------------------------------------------------------ RES and BLK --
    with p.phase("RES_I1"):
        with p.when(model):
            p.rule("inR", [])
        with p.when(ctrl, "!ctx_fo"):
            p.rule("pp", v_copy("r_pp"))
        goto("RES_I1", "RES_I2")
    with p.phase("RES_I2"):
        goto("RES_I2", "RES")
    with p.phase("RES"):
        with p.when(cell, "ne", "!c_push"):
            for d in DIRS:
                b = OPP[d]                     # the cell behind me, along the push
                p.add("jR", v_const(1), f"b_dir{d}", f"n{b}_c_rp", f"!same{b}", "!c_border")
                # the border resists only a model that is not on its way out
                p.add("jR", v_const(1), f"b_dir{d}", f"n{b}_c_rp", f"!same{b}", "c_border",
                      f"!n{b}_c_gout")
        with p.when(model, "a_jR", "!inR", "!push"):
            p.rule("inR", v_const(1))
            p.add("chg", v_const(1))
        quiet("RES", "BLK1")
    with p.phase("BLK1"):
        with p.when(model, "inR"):
            # alive, or too heavy for the pusher, or a wall that is not on its way out
            p.add("blk", v_const(1), "alive")
            p.add("blk", v_const(1), "!alive", "wall", "!gout")
            p.add("blk", v_pos(aff(w=1, b_pp=-1)), "!alive", "!wall")
            p.add("blk", v_pos(aff(w=1, b_pp=-1)), "!alive", "wall", "gout")
        goto("BLK1", "BLK2")
    with p.phase("BLK2"):
        with p.when(ctrl):
            p.rule("P_BLK2", [])
        with p.when(ctrl, "!ctx_fo"):
            # a player's push: blocked = rejected (no settle); else commit
            p.rule("done", v_const(1), "any_blk")
            p.rule("P_DONE", v_const(1), "any_blk")
            p.rule("ok", v_const(1), "!any_blk")
            p.rule("la_move", v_const(1), "!any_blk")
            p.rule("P_COMMIT", v_const(1), "!any_blk")
        with p.when(ctrl, "ctx_fo"):
            # a border probe: report and decide in FO_D
            p.rule("fo_ok", [], "any_blk")
            p.rule("fo_ok", v_const(1), "!any_blk")
            p.rule("P_FO_D", v_const(1))
    with p.phase("COMMIT"):
        with p.when(model):
            for d in DIRS:
                p.rule(f"d{d}", v_const(1), f"b_dir{d}", "inR")
                p.rule(f"d{d}", v_const(1), f"b_dir{d}", "push")
            p.rule("push", [])
            p.rule("inR", [])
        with p.when(ctrl):
            for d in DIRS:
                p.rule(f"dir{d}", [])
        goto("COMMIT", "RS1")

    # ------------------------------------------------------- the round --
    with p.phase("RS1"):            # cells refresh their copies of dir
        goto("RS1", "RS2")
    with p.phase("RS2"):            # OccupyNewPos
        shift_rules()
        goto("RS2", "RS3")
    with p.phase("RS3"):
        same_rules()
        goto("RS3", "DTH_I1")

    # ---------------------------------------------- death checks (DTH) --
    with p.phase("DTH_I1"):
        with p.when(model):
            for lane in ("F1", "F2", "HV1"):
                p.rule(lane, [])
            p.rule("U1", v_aff(aff(fish1=1, alive=1, one=-1)))     # the living small fish
            p.rule("U2", v_aff(aff(fish2=1, alive=1, one=-1)))     # the living big fish
            p.rule("V1", v_aff(aff(fish1=1, alive=1, one=-1)))
            p.rule("OW", v_copy("wall"))
            p.rule("SP", v_copy("wall"), "!alive")
            p.rule("SP", v_min1(aff(wall=1, fish2=1)), "alive")      # wall, or power >= HEAVY
        goto("DTH_I1", "DTH_I2")
    with p.phase("DTH_I2"):
        goto("DTH_I2", "DTH")
    with p.phase("DTH"):
        with p.when(cell, "ne", "!sameD"):
            for lane in ("U1", "U2", "V1", "OW", "SP"):
                p.add(f"j{lane}", v_const(1), f"nD_c_{lane}")
        with p.when(model, "!wall"):
            # CollectWhoIsFalling: through inert non-falling items; falling ones are collected
            for f in ("1", "2"):
                with p.when("!alive", f"a_jU{f}"):
                    p.rule(f"U{f}", v_const(1), "!dD", f"!U{f}")
                    p.add("chg", v_const(1), "!dD", f"!U{f}")
                    p.rule(f"F{f}", v_const(1), "dD")
            # CollectWhoIsHeavier for the small fish (power LIGHT): heavy items are
            # collected, everything else (living fish included) is passed through
            with p.when("a_jV1", "!V1"):
                p.rule("V1", v_const(1), "alive")
                p.add("chg", v_const(1), "alive")
                p.rule("V1", v_const(1), "!alive", "!hw")
                p.add("chg", v_const(1), "!alive", "!hw")
            p.rule("HV1", v_const(1), "a_jV1", "!alive", "hw")
            # IsOnWall / IsOnStrongPad(HEAVY) for items, through items only
            with p.when("!alive"):
                p.rule("OW", v_const(1), "a_jOW", "!OW")
                p.add("chg", v_const(1), "a_jOW", "!OW")
                p.rule("SP", v_const(1), "a_jSP", "!SP")
                p.add("chg", v_const(1), "a_jSP", "!SP")
        quiet("DTH", "HB0")

    # ------------------------------- CheckDeadMove: IsOnHolderBacks (HB) --
    with p.phase("HB0"):
        with p.when(cell, "ne", "!sameD"):
            p.add("jAF", v_const(1), "nD_c_alive")
        with p.when(ctrl):
            p.rule("P_HB0", [])
            p.rule("P_HB1", v_const(1), "la_move")
            p.rule("P_DTH_D1", v_const(1), "!la_move")
    with p.phase("HB1"):
        # candidates: inert items that moved sideways or down and rest on a living fish
        with p.when(model):
            p.rule("cand", v_aff(aff(dL=1, dR=1, dD=1)), "a_jAF", "!alive")
            p.rule("cand", [], "a_jAF", "alive")
            p.rule("cand", [], "!a_jAF")
        goto("HB1", "HB_I1")
    with p.phase("HB_I1"):
        with p.when(ctrl):
            p.rule("sel", v_copy("r_hb"))
            p.rule("P_HB_I1", [])
            p.rule("P_HB_I2", v_const(1), "any_cand")
            p.rule("P_DTH_D1", v_const(1), "!any_cand")
        with p.when(model):
            p.rule("Z", [])
            p.rule("isr", [])
    with p.phase("HB_I2"):
        with p.when(model):
            p.rule("isr", v_eq(aff(mid=1), aff(b_sel=1)))
        goto("HB_I2", "HB")
    with p.phase("HB"):
        with p.when(cell, "ne", "!sameU"):
            p.add("jZ", v_const(1), "nU_c_Zr")
            p.add("jRS", v_const(1), "nU_c_isr")
        with p.when(model, "a_jZ", "!Z", "!isr", "!alive", "!wall"):
            p.rule("Z", v_const(1))
            p.add("chg", v_const(1))
        quiet("HB", "HB_D1")
    with p.phase("HB_D1"):
        # pads under the candidate: walls, and fish that are not directly under it
        with p.when(model, "a_jZ"):
            p.add("pbad", v_const(1), "wall", "!alive")
            p.add("pbad", v_const(1), "alive", "!a_jRS")
        with p.when(model):
            p.rule("dbr", v_copy("a_jRS"))      # directly under the candidate (the pulse is gone by HB_D3)
        goto("HB_D1", "HB_D2")
    with p.phase("HB_D2"):
        with p.when(ctrl):
            p.rule("pbad_c", v_min1(aff(any_pbad=1)))
        goto("HB_D2", "HB_D3")
    with p.phase("HB_D3"):
        with p.when(model, "alive", "dbr", "!b_pbad_c"):
            p.rule("rdie", v_const(1))
        with p.when(model, "isr"):
            p.rule("cand", [])
        goto("HB_D3", "HB_I1")

    # ------------------------------------------- deaths: decide (DTH_D) --
    with p.phase("DTH_D1"):
        with p.when(model, "!alive"):
            p.add("kF1", v_const(1), "F1", "!OW")
            p.add("kF2", v_const(1), "F2", "!OW")
            p.add("kS", v_const(1), "HV1", "!SP")
        goto("DTH_D1", "DTH_D2")
    with p.phase("DTH_D2"):
        with p.when(ctrl):
            for a, b in (("k_F1", "any_kF1"), ("k_F2", "any_kF2"), ("k_S", "any_kS")):
                p.rule(a, v_min1(aff((b, 1))))
        goto("DTH_D2", "DTH_D3")
    with p.phase("DTH_D3"):
        with p.when(model, "alive", "!rdie"):
            p.rule("rdie", v_const(1), "fish1", "b_la_fall", "b_k_F1")
            p.rule("rdie", v_const(1), "fish2", "b_la_fall", "b_k_F2")
            p.rule("rdie", v_const(1), "fish1", "!b_la_fall", "b_k_S")
            p.rule("rdie", v_const(1), "fish1", "b_la_fall", "!b_k_F1", "b_k_S")
        goto("DTH_D3", "CS")

    # ------------------------------------------------ ChangeState (CS) --
    with p.phase("CS"):
        with p.when(model):
            for d in DIRS:
                p.rule(f"d{d}", [])
            p.rule("left", v_aff(aff(one=1, left=-1)), "rturn")
            p.rule("rturn", [])
            with p.when("rdie"):
                p.rule("alive", [])
                p.rule("death", v_const(DEATH_ROUNDS))
                p.rule("rdie", [])
            with p.when("!rdie", "!lost", "dpos"):
                p.rule("death", v_copy("death", -1))
                p.rule("rem", v_eq(aff(death=1), aff(one=1)))
        with p.when(ctrl):
            p.rule("la_move", [])
            p.rule("la_fall", [])
            p.rule("went", [])
        goto("CS", "CS2")
    with p.phase("CS2"):            # cells pick up the removal flag
        goto("CS2", "CS3")
    with p.phase("CS3"):            # Unmask + ChangeRemove
        with p.when(cell, "inroom", "c_rem"):
            p.rule("occ", [])
            p.rule("occ2", [])
        with p.when(model, "rem"):
            p.rule("lost", v_const(1))
            p.rule("w", [])
            p.rule("px", v_const(REMOVED + POFF))
            p.rule("py", v_const(REMOVED + POFF))
            p.rule("rem", [])
        goto("CS3", "FO1")

    # --------------------------------------------------- Fallout (FO) --
    with p.phase("FO1"):
        same_rules()
        with p.when(model, "gout", "!lost", "!moving"):
            with p.when("!a_one"):          # IsFullyOut -> ChangeGoOut
                p.rule("out", v_const(1))
                p.rule("lost", v_const(1))
                p.rule("w", [])
                p.rule("px", v_const(REMOVED + POFF))
                p.rule("py", v_const(REMOVED + POFF))
            p.rule("gocand", v_min1(aff(a_eL=1, a_eR=1, a_eU=1, a_eD=1)), "a_one")
        goto("FO1", "FO2")
    with p.phase("FO2"):            # the lowest-index model still to try; probe left first
        with p.when(ctrl):
            p.rule("sel", v_copy("r_fo"))
            p.rule("P_FO2", [])
            p.rule("P_FO3", v_const(1), "any_gocand")
            p.rule("P_ST_I1", v_const(1), "!any_gocand", "!went")
            p.rule("la_move", v_const(1), "!any_gocand", "went")
            p.rule("P_RS1", v_const(1), "!any_gocand", "went")
            p.rule("dirL", v_const(1), "any_gocand")
            for d in ("R", "U", "D"):
                p.rule(f"dir{d}", [], "any_gocand")
            p.rule("ctx_fo", v_const(1), "any_gocand")
            p.rule("pp", v_const(FIXED), "any_gocand")
    with p.phase("FO3"):            # the candidate becomes the pusher of a border probe
        with p.when(model):
            p.rule("push", v_eq(aff(mid=1), aff(b_sel=1)))
            p.rule("inR", [])
        goto("FO3", "RES_I2")
    with p.phase("FO_D"):
        with p.when(ctrl):
            p.rule("P_FO_D", [])
        for i, d in enumerate(DIRS):
            touch = f"r_t{d}"
            with p.when(ctrl, f"dir{d}"):
                p.rule("went", v_const(1), "fo_ok", touch)
                p.rule("P_FO_EXIT", v_const(1), "fo_ok", touch)
                nxt = DIRS[i + 1] if i + 1 < len(DIRS) else None
                for fail in (("!fo_ok",), ("fo_ok", f"!{touch}")):
                    if nxt:
                        p.rule(f"dir{d}", [], *fail)
                        p.rule(f"dir{nxt}", v_const(1), *fail)
                        p.rule("P_RES_I1", v_const(1), *fail)
                    else:
                        p.rule("P_FO_NEXT", v_const(1), *fail)
    with p.phase("FO_EXIT"):        # ChangeGoingOut + MoveDirBrute toward the border
        with p.when(model):
            for d in DIRS:
                p.rule(f"d{d}", v_const(1), f"b_dir{d}", "inR")
                p.rule(f"d{d}", v_const(1), f"b_dir{d}", "push")
            p.rule("w", v_const(FIXED), "push")
        goto("FO_EXIT", "FO_NEXT")
    with p.phase("FO_NEXT"):
        with p.when(model):
            p.rule("gocand", [], "push")
            p.rule("gocand", [], "!push", "moving")
            p.rule("push", [])
            p.rule("inR", [])
        with p.when(ctrl):
            p.rule("ctx_fo", [])
            for d in DIRS:
                p.rule(f"dir{d}", [])
        goto("FO_NEXT", "FO2")

    # ------------------------------------------------- Landslip (ST) --
    with p.phase("ST_I1"):
        with p.when(model):
            p.rule("ST", v_min1(aff(wall=1, alive=1, lost=1, border=1)))
        goto("ST_I1", "ST_I2")
    with p.phase("ST_I2"):
        goto("ST_I2", "ST")
    with p.phase("ST"):
        with p.when(cell, "ne", "!sameD"):
            p.add("jST", v_const(1), "nD_c_ST")
        with p.when(model, "a_jST", "!ST", "!isnull"):
            p.rule("ST", v_const(1))
            p.add("chg", v_const(1))
        quiet("ST", "FALL")
    with p.phase("FALL"):
        with p.when(model, "!ST", "!isnull", "a_one"):
            p.rule("dD", v_const(1))
            p.add("fallp", v_const(1))
        goto("FALL", "FALL2")
    with p.phase("FALL2"):
        with p.when(ctrl):
            p.rule("P_FALL2", [])
            p.rule("la_fall", v_const(1), "any_fallp")
            p.rule("P_RS1", v_const(1), "any_fallp")
            p.rule("done", v_const(1), "!any_fallp")
            p.rule("P_DONE", v_const(1), "!any_fallp")
    with p.phase("DONE"):
        pass
    assert set(p.phases) <= set(PHASES), set(p.phases) - set(PHASES)
    return p


class Board:
    """Token layout of one level (room + 1-cell margin), built once per level."""

    def __init__(self, prog: Prog, level: Level):
        self.prog, self.level = prog, level
        F = prog.fields
        M = len(level.models)
        self.M = M
        W, H = level.width, level.height
        self.W, self.H = W, H
        self.Wp, self.Hp = W + 2, H + 2
        n_models = M + 2
        self.n = 2 + n_models + self.Wp * self.Hp
        self.model_tok = np.arange(2, 2 + n_models)
        self.cells = np.arange(2 + n_models, self.n)
        x0 = np.zeros((self.n, len(F)))
        x0[:, F["one"]] = 1
        x0[0, F["t_sink"]] = 1
        x0[1, F["t_ctrl"]] = 1
        x0[1, F["P_INIT"]] = 1
        for mid in range(n_models):
            t = self.model_tok[mid]
            x0[t, F["t_model"]] = 1
            x0[t, F["mid"]], x0[t, F["mid2"]] = mid, mid * mid
            if mid == 0:
                x0[t, F["isnull"]] = 1
            elif mid == M + 1:
                x0[t, F["border"]] = 1
                x0[t, F["w"]] = FIXED
                x0[t, F["wall"]] = 1
            else:
                md = level.models[mid - 1]
                weight, power, alive = md.params
                x0[t, F["pw"]] = power
                x0[t, F["gout"]] = md.goal_out
                x0[t, F["fish1"]] = md.kind == "fish_small"
                x0[t, F["fish2"]] = md.kind == "fish_big"
        for i in range(self.Wp * self.Hp):
            yy, xx = divmod(i, self.Wp)
            rx, ry = xx - 1, yy - 1
            t = self.cells[i]
            x0[t, F["t_cell"]] = 1
            x0[t, F["cx"]], x0[t, F["cy"]] = xx + 2, yy + 2
            x0[t, F["c2"]] = (xx + 2) ** 2 + (yy + 2) ** 2
            inroom = 0 <= rx < W and 0 <= ry < H
            x0[t, F["inroom"]] = inroom
            x0[t, F["eL"]], x0[t, F["eR"]] = inroom and rx == 0, inroom and rx == W - 1
            x0[t, F["eU"]], x0[t, F["eD"]] = inroom and ry == 0, inroom and ry == H - 1
        self.x0 = x0
        nb = {}
        for d, (dx, dy) in DXY.items():
            idx = np.zeros(len(self.cells), dtype=np.int64)
            for i in range(self.Wp * self.Hp):
                yy, xx = divmod(i, self.Wp)
                X2, Y2 = xx + dx, yy + dy
                idx[i] = self.cells[Y2 * self.Wp + X2] if 0 <= X2 < self.Wp and 0 <= Y2 < self.Hp else 0
            nb[(dx, dy)] = idx
        self.geo = Geometry(n=self.n, ctrl=1, sink=0, cells=self.cells, model_tok=self.model_tok, neighbor=nb,
                            by_type={"t_cell": self.cells, "t_model": self.model_tok,
                                     "t_ctrl": np.array([1]), "t_sink": np.array([0])})

    def embed(self, state, move: str) -> np.ndarray:
        """state: per model [x, y, left, alive, out, lost, death] (as `ffsolve trace`)."""
        F = self.prog.fields
        x = self.x0.copy()
        M = self.M
        occ = np.zeros((self.Hp, self.Wp), dtype=np.int64)
        occ[0, :] = occ[-1, :] = occ[:, 0] = occ[:, -1] = M + 1
        for i, md in enumerate(self.level.models):
            sx, sy, left, alive, out, lost, death = state[i]
            t = self.model_tok[i + 1]
            weight = md.params[0]
            x[t, F["px"]], x[t, F["py"]] = sx + POFF, sy + POFF
            x[t, F["left"]], x[t, F["alive"]] = left, alive
            x[t, F["out"]], x[t, F["lost"]], x[t, F["death"]] = out, lost, death
            x[t, F["w"]] = 0 if lost else weight
            x[t, F["wall"]] = (not lost) and weight >= FIXED
            x[t, F["hw"]] = (not lost) and weight >= HEAVY
            if not lost:
                for dx, dy in md.cells:
                    cx, cy = sx + dx, sy + dy
                    if 0 <= cx < self.W and 0 <= cy < self.H:
                        occ[cy + 1, cx + 1] = i + 1
        flat = occ.reshape(-1)
        x[self.cells, F["occ"]] = flat
        x[self.cells, F["occ2"]] = flat * flat
        sym = {"u": ("U", "S"), "d": ("D", "S"), "l": ("L", "S"), "r": ("R", "S"),
               "U": ("U", "B"), "D": ("D", "B"), "L": ("L", "B"), "R": ("R", "B")}[move]
        x[1, F["m" + sym[0]]] = 1
        x[1, F["m" + sym[1]]] = 1
        return x

    def readout(self, x: np.ndarray):
        F = self.prog.fields
        out = []
        for i in range(len(self.level.models)):
            t = self.model_tok[i + 1]
            v = lambda f: int(round(x[t, F[f]]))
            out.append([v("px") - POFF, v("py") - POFF, v("left"), v("alive"), v("out"), v("lost"), v("death")])
        return int(round(x[1, F["ok"]])), out


def run_move(block, board: Board, state, move: str, dense: bool = False, cap: int = 50000, trace=None):
    """One move: returns (ok, new state, loops, final residual stream)."""
    F = block.prog.fields
    x = board.embed(state, move)
    phases = PHASES
    pcols = [F[f"P_{ph}"] for ph in phases]
    loops = 0
    while x[1, F["done"]] < 0.5:
        if loops >= cap:
            raise RuntimeError("no halt")
        ph = phases[int(np.argmax(x[1, pcols]))]
        if trace is not None:
            trace.append(ph)
        x = block.step_dense(x) if dense else block.step_fast(x, board.geo, ph)
        loops += 1
    ok, st = board.readout(x)
    return ok, st, loops, x
