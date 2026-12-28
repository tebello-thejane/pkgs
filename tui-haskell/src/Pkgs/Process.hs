-- | Running pkgs, the only source of data, and the clipboard (SPEC-tui §4, §8).
-- No package-manager command is run here: 'copyWith' only hands text to a clipboard.
module Pkgs.Process
  ( Observation (..), Msg (..), CacheResult (..), DiffResult (..)
  , locate, readCache, streamLive, runDiff, runSnapshot
  , Backend (..), pickBackend, backendName, copyWith, osc52
  ) where

import Control.Concurrent (forkIO)
import Control.Concurrent.MVar
import Control.Exception (IOException, evaluate, try)
import Data.ByteString (ByteString)
import Data.ByteString qualified as B
import Data.ByteString.Base64 qualified as B64
import Data.ByteString.Char8 qualified as BC
import Data.Maybe (fromMaybe, isJust)
import Data.Text (Text)
import Data.Text qualified as T
import Data.Text.Encoding (decodeUtf8Lenient, encodeUtf8)
import System.Directory
import System.Environment (lookupEnv)
import System.Exit
import System.IO
import System.Process

import Pkgs.Model

-- | Which observation @diff@ and @snapshot@ act on. 'Fresh' (no flag: pkgs collects again)
-- is for a pkgs that predates run ids and rejects both flags.
data Observation = Run !Text | Cached | Fresh deriving (Eq, Show)

observationArgs :: Observation -> [String]
observationArgs = \case Run i -> ["--run", T.unpack i]; Cached -> ["--cached"]; Fresh -> []

data CacheResult = CacheLoaded !Envelope | NoCache | CacheFailed !Text deriving (Eq, Show)
data DiffResult = DiffLoaded !Diff | NoSnapshot | DiffFailed !Text deriving (Eq, Show)

-- | Everything that reaches the app from outside. An 'Int' names the run or request it
-- answers, so a late reply to an abandoned one can be dropped.
data Msg
  = MCache !Int !CacheResult
  | MLive !Int !Event
  | MLiveFailed !Int !Text
  | MDiff !Int !DiffResult
  | MSnapshot !(Either Text Text)
  | MCopied !Text !(Either Text ())
  | MToastExpired !Int
  deriving (Eq, Show)

-- | @--pkgs-bin@, then @PKGS_BIN@, then @pkgs@ on PATH.
locate :: Maybe FilePath -> IO (Maybe FilePath)
locate explicit = do
  env <- lookupEnv "PKGS_BIN"
  findExecutable (fromMaybe (maybe "pkgs" (\e -> if null e then "pkgs" else e) env) explicit)

run :: FilePath -> [String] -> IO (Either Text (Int, ByteString, ByteString))
run bin args = attempt $ do
  (_, Just out, Just err, ph) <- createProcess (proc bin args)
    { std_in = NoStream, std_out = CreatePipe, std_err = CreatePipe }
  errText <- drain err
  body <- B.hGetContents out
  e <- takeMVar errText
  code <- waitForProcess ph
  pure (exitInt code, body, e)

attempt :: IO a -> IO (Either Text a)
attempt act = either (\e -> Left (T.pack (show (e :: IOException)))) Right <$> try act

-- | Read a pipe on its own thread, so a chatty child never blocks on it.
drain :: Handle -> IO (MVar ByteString)
drain h = do
  v <- newEmptyMVar
  _ <- forkIO (attempt (B.hGetContents h) >>= putMVar v . either (const "") id)
  pure v

exitInt :: ExitCode -> Int
exitInt = \case ExitSuccess -> 0; ExitFailure n -> n

-- | pkgs's own @pkgs: …@ line when there is one, else the first line, else the exit code.
errorLine :: ByteString -> Int -> Text
errorLine raw code = case filter ("pkgs:" `T.isPrefixOf`) ls ++ ls of
  l : _ -> l
  [] -> "exit " <> T.pack (show code)
  where ls = filter (not . T.null) (map T.strip (T.lines (decodeUtf8Lenient raw)))

describe :: ParseError -> Text
describe = \case
  BadSchema n -> "pkgs schema " <> T.pack (show n) <> ", this TUI speaks 1"
  Malformed m -> "unreadable reply: " <> T.pack (take 80 m)

readCache :: FilePath -> IO CacheResult
readCache bin = run bin ["list", "--cached", "--json"] >>= \case
  Left e -> pure (CacheFailed e)
  Right (3, _, _) -> pure NoCache
  Right (c, out, _) | c `elem` [0, 2] -> evaluate (either (CacheFailed . describe) CacheLoaded (parseEnvelope out))
  Right (c, _, err) -> pure (CacheFailed (errorLine err c))

runDiff :: FilePath -> Observation -> IO DiffResult
runDiff bin obs = run bin (["diff", "--json"] ++ observationArgs obs) >>= \case
  Left e -> pure (DiffFailed e)
  -- Exit 2 is "a source failed"; the diff itself is still printed.
  Right (c, out, _) | c `elem` [0, 2], not (B.null out) ->
    evaluate (either (DiffFailed . describe) DiffLoaded (parseDiff out))
  -- Exit 3 also means "that run id is gone"; only a missing baseline is the empty state.
  Right (3, _, err) | "snapshot" `T.isInfixOf` T.toLower (errorLine err 3) -> pure NoSnapshot
  Right (c, _, err) -> pure (DiffFailed (errorLine err c))

runSnapshot :: FilePath -> Observation -> IO (Either Text Text)
runSnapshot bin obs = run bin (["snapshot", "--json"] ++ observationArgs obs) >>= \case
  Left e -> pure (Left e)
  Right (c, out, _) | c `elem` [0, 2], not (B.null out) ->
    pure (either (Left . describe) Right (parseSnapshotId out))
  Right (c, _, err) -> pure (Left (errorLine err c))

data StreamEnd = Ended | ShortRead | Broken !Text

-- | @pkgs list --jsonl@, one message per event as it arrives. A run that never reaches
-- @end@ finishes with 'MLiveFailed'.
streamLive :: FilePath -> Int -> (Msg -> IO ()) -> IO ()
streamLive bin n send = attempt start >>= \case
  Left e -> send (MLiveFailed n e)
  Right (out, err, ph) -> do
    errText <- drain err
    loop out >>= \case
      Ended -> () <$ waitForProcess ph
      Broken problem -> terminateProcess ph >> waitForProcess ph >> send (MLiveFailed n problem)
      ShortRead -> do
        code <- waitForProcess ph
        e <- takeMVar errText
        send (MLiveFailed n (errorLine e (exitInt code)))
  where
    start = do
      (_, Just out, Just err, ph) <- createProcess (proc bin ["list", "--jsonl"])
        { std_in = NoStream, std_out = CreatePipe, std_err = CreatePipe }
      pure (out, err, ph)
    loop out = attempt (BC.hGetLine out) >>= \case
      Left _ -> pure ShortRead
      Right line
        | BC.all (`elem` (" \t\r" :: String)) line -> loop out
        | otherwise -> evaluate (parseEvent line) >>= \case
            Left (BadSchema s) -> pure (Broken (describe (BadSchema s)))
            Left (Malformed _) -> pure (Broken ("malformed line: " <> T.take 60 (decodeUtf8Lenient line)))
            Right EvUnknown -> loop out
            Right ev@EvEnd {} -> send (MLive n ev) >> pure Ended
            Right ev -> send (MLive n ev) >> loop out

data Backend = Clip | WlCopy | Xclip | Xsel | Osc52 deriving (Eq, Show)

backendName :: Backend -> Text
backendName = \case
  Clip -> "clip.exe"; WlCopy -> "wl-copy"; Xclip -> "xclip"; Xsel -> "xsel"; Osc52 -> "OSC 52"

clipExe :: FilePath
clipExe = "/mnt/c/Windows/System32/clip.exe"

-- | First usable backend in the spec's order, unless one is forced.
pickBackend :: Maybe String -> IO Backend
pickBackend forced = do
  interop <- (||) <$> doesFileExist "/proc/sys/fs/binfmt_misc/WSLInterop" <*> set "WSL_INTEROP"
  clip <- doesFileExist clipExe
  wayland <- (&&) <$> set "WAYLAND_DISPLAY" <*> has "wl-copy"
  display <- set "DISPLAY"
  xclip <- has "xclip"
  xsel <- has "xsel"
  pure $ case forced of
    Just "clip" -> Clip
    Just "wl" -> WlCopy
    Just "x" -> if xsel && not xclip then Xsel else Xclip
    Just _ -> Osc52
    Nothing | interop && clip -> Clip
            | wayland -> WlCopy
            | display && xclip -> Xclip
            | display && xsel -> Xsel
            | otherwise -> Osc52
  where
    set v = maybe False (not . null) <$> lookupEnv v
    has b = isJust <$> findExecutable b

-- | Copy through an external program. 'Osc52' goes through the terminal instead ('osc52').
copyWith :: Backend -> Text -> IO (Either Text ())
copyWith backend text = case backend of
  Clip -> pipe clipExe []
  WlCopy -> pipe "wl-copy" []
  Xclip -> pipe "xclip" ["-selection", "clipboard"]
  Xsel -> pipe "xsel" ["--clipboard", "--input"]
  Osc52 -> pure (Left "OSC 52 needs the terminal")
  where
    pipe prog args = fmap (either Left id) . attempt $
      withFile "/dev/null" WriteMode $ \null' -> do
        (Just h, _, _, ph) <- createProcess (proc prog args)
          { std_in = CreatePipe, std_out = UseHandle null', std_err = UseHandle null' }
        B.hPut h (encodeUtf8 text)
        hClose h
        waitForProcess ph >>= \case
          ExitSuccess -> pure (Right ())
          ExitFailure n -> pure (Left (T.pack (prog <> ": exit " <> show n)))

osc52 :: Text -> ByteString
osc52 text = "\ESC]52;c;" <> B64.encode (encodeUtf8 text) <> "\a"
