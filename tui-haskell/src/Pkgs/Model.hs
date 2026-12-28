-- | The pkgs JSON contract, schema 1 (SPEC-pkgs §6), as types.
module Pkgs.Model
  ( Package (..), Source (..), Envelope (..), Copy (..), Group (..), Duplicates (..)
  , Diff (..), Event (..), ParseError (..), RowKey
  , parseEnvelope, parseDiff, parseEvent, parseSnapshotId, repairSurrogates
  ) where

import Data.Aeson
import Data.Aeson.Types (Parser, parseEither)
import Data.Bits (shiftL, (.|.))
import Data.ByteString (ByteString)
import Data.ByteString qualified as B
import Data.ByteString.Char8 qualified as BC
import Data.ByteString.Lazy qualified as BL
import Data.Char (digitToInt, isHexDigit)
import Data.Map.Strict (Map)
import Data.Maybe (fromMaybe)
import Data.Text (Text)
import Data.Text qualified as T
import Data.Text.Encoding (decodeUtf8Lenient)

-- | Opaque identity of a row: the source plus pkgs's @instance_id@.
type RowKey = (Text, Text)

data Package = Package
  { pName :: !Text
  , pVersion :: !(Maybe Text)
  , pSource :: !Text
  , pScope :: !Text
  , pPath :: !(Maybe Text)
  , pBins :: ![Text]
  , pInstalledAt :: !(Maybe Text)
  , pBasis :: !Text
  , pRequested :: !Bool
  , pOrigin :: !(Maybe Text)
  , pCommands :: !(Map Text Text)
  , pExtra :: !Object
  , pKey :: !RowKey
  } deriving (Eq, Show)

instance FromJSON Package where
  parseJSON = withObject "Package" $ \o -> do
    pName <- o .: "name"
    pVersion <- o .:? "version"
    pSource <- o .: "source"
    pScope <- o .:? "scope" .!= ""
    pPath <- o .:? "path"
    pBins <- o .:? "bins" .!= []
    pInstalledAt <- o .:? "installed_at"
    pBasis <- o .:? "installed_at_basis" .!= "unknown"
    pRequested <- o .:? "requested" .!= True
    pOrigin <- o .:? "origin"
    pCommands <- o .:? "commands" .!= mempty
    pExtra <- o .:? "extra" .!= mempty
    inst <- o .:? "instance_id"
    -- pkgs 0.1.0 emits no instance_id. The fallback is opaque and knows no adapter rule.
    let opaque = T.intercalate "\0"
          [pName, fromMaybe "" pPath, decodeUtf8Lenient (BL.toStrict (encode pExtra))]
        pKey = (pSource, fromMaybe opaque inst)
    pure Package {..}

data Source = Source
  { sId :: !Text, sLabel :: !Text, sAvailable :: !Bool, sEnabled :: !Bool, sError :: !(Maybe Text) }
  deriving (Eq, Show)

instance FromJSON Source where
  parseJSON = withObject "Source" $ \o -> do
    sId <- o .: "id"
    Source sId <$> o .:? "label" .!= sId <*> o .:? "available" .!= True
               <*> o .:? "enabled" .!= True <*> o .:? "error"

data Copy = Copy
  { cPath :: !Text, cState :: !Text, cVersion :: !(Maybe Text), cOwner :: !(Maybe RowKey) }
  deriving (Eq, Show)

instance FromJSON Copy where
  parseJSON = withObject "Copy" $ \o -> do
    src <- o .:? "source"
    inst <- o .:? "instance_id"
    Copy <$> o .: "path" <*> o .: "state" <*> o .:? "version" <*> pure ((,) <$> src <*> inst)

data Group = Group { gCommand :: !Text, gCopies :: ![Copy] } deriving (Eq, Show)

instance FromJSON Group where
  parseJSON = withObject "Group" $ \o -> Group <$> o .: "command" <*> o .: "copies"

data Duplicates = Duplicates { dComplete :: !Bool, dGroups :: ![Group] } deriving (Eq, Show)

instance FromJSON Duplicates where
  parseJSON = withObject "Duplicates" $ \o -> Duplicates <$> o .:? "complete" .!= True <*> o .: "groups"

data Envelope = Envelope
  { eGeneratedAt :: !(Maybe Text), eRunId :: !(Maybe Text), eSources :: ![Source]
  , ePackages :: ![Package], eDuplicates :: !(Maybe Duplicates) }
  deriving (Eq, Show)

instance FromJSON Envelope where
  parseJSON = withObject "Envelope" $ \o ->
    Envelope <$> o .:? "generated_at" <*> o .:? "run_id" <*> o .: "sources"
             <*> o .: "packages" <*> o .:? "duplicates"

data Diff = Diff
  { dBaseline :: !Text, dAdded :: ![Package], dRemoved :: ![Package], dChanged :: ![(Package, Package)] }
  deriving (Eq, Show)

instance FromJSON Diff where
  parseJSON = withObject "Diff" $ \o ->
    Diff <$> o .: "baseline" <*> o .: "added" <*> o .: "removed" <*> (o .: "changed" >>= traverse pair)
    where pair = withObject "change" $ \c -> (,) <$> c .: "before" <*> c .: "after"

data Event
  = EvStart !(Maybe Text) !(Maybe Text) ![Source]  -- ^ generated_at, run_id, sources
  | EvSource !Source ![Package]
  | EvEnd !Int !(Maybe Duplicates)
  | EvUnknown
  deriving (Eq, Show)

data ParseError = BadSchema !Int | Malformed !String deriving (Eq, Show)

parseWith :: (Value -> Parser a) -> ByteString -> Either ParseError a
parseWith p raw = do
  v <- either (Left . Malformed) Right (eitherDecodeStrict (repairSurrogates raw))
  either (Left . Malformed) Right (parseEither p v)

-- | The schema is checked before the shape: a newer schema is reported as such.
checked :: FromJSON a => ByteString -> Either ParseError a
checked raw = parseWith (withObject "document" (.: "schema")) raw >>= \case
  1 -> parseWith parseJSON raw
  n -> Left (BadSchema n)

parseEnvelope :: ByteString -> Either ParseError Envelope
parseEnvelope = checked

parseDiff :: ByteString -> Either ParseError Diff
parseDiff = checked

parseSnapshotId :: ByteString -> Either ParseError Text
parseSnapshotId = parseWith (withObject "snapshot" (.: "id"))

-- | One @--jsonl@ line. Only @start@ carries a schema.
parseEvent :: ByteString -> Either ParseError Event
parseEvent raw = either Left id $ parseWith go raw
  where
    go = withObject "event" $ \o -> o .: "event" >>= \k -> case k :: Text of
      "start" -> o .: "schema" >>= \case
        1 -> Right <$> (EvStart <$> o .:? "generated_at" <*> o .:? "run_id" <*> o .: "sources")
        n -> pure (Left (BadSchema n))
      "source" -> Right <$> (EvSource <$> o .: "source" <*> o .: "packages")
      "end" -> Right <$> (EvEnd <$> o .:? "exit" .!= 0 <*> o .:? "duplicates")
      _ -> pure (Right EvUnknown)

-- | Python writes a file-name byte that is not UTF-8 as a lone surrogate escape, which no
-- 'Text' can hold. Each becomes U+FFFD, so one odd file name does not fail the whole run.
repairSurrogates :: ByteString -> ByteString
repairSurrogates raw
  | not ("\\ud" `B.isInfixOf` raw || "\\uD" `B.isInfixOf` raw) = raw
  | otherwise = B.concat (go raw)
  where
    go s = case BC.break (== '\\') s of
      (a, r) | B.null r -> [a]
             | Just u <- unit r -> a : escape u r
             | otherwise -> a : B.take 2 r : go (B.drop 2 r)
    escape u r
      | isHigh u, Just l <- unit (B.drop 6 r), isLow l = B.take 12 r : go (B.drop 12 r)
      | isHigh u || isLow u = "\\ufffd" : go (B.drop 6 r)
      | otherwise = B.take 6 r : go (B.drop 6 r)
    isHigh u = u >= 0xD800 && u < 0xDC00
    isLow u = u >= 0xDC00 && u < 0xE000
    unit :: ByteString -> Maybe Int
    unit r | "\\u" `B.isPrefixOf` r, B.length h == 4, BC.all isHexDigit h
               = Just (BC.foldl' (\n c -> n `shiftL` 4 .|. digitToInt c) 0 h)
           | otherwise = Nothing
      where h = B.take 4 (B.drop 2 r)
